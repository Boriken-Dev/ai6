# Configuration

AI6 keeps two kinds of configuration apart:

- **One bootstrap file, `ai6.cfg`,** on each host or for each user holds only what a process
  needs before it can reach anything else: where the configuration provider and the Registry are,
  the passwords to reach them, the host's own directories, its listeners, and how it checks the
  provider libraries it loads. A Station, the `ai6` command, Universal Exports, `ai6ctl` and Outer
  Office on the desktop all read it, each taking its own sections.
- **A configuration provider** holds everything else as records: Operations, Agents and
  roles, covers, Theaters, loadouts and account pools, Cable settings, provider library
  pins, each Station's runtime settings and TLS policy, and Universal Exports' sign-in and
  role policy. Every Station of a deployment, and Universal Exports, read the same provider.

## The bootstrap file

### Where it is found

The first place that has a file wins; files are never merged, and with none every key is at
its default. The working directory is never searched: a daemon's working directory is
arbitrary, and a checkout could plant a file there.

1. `--config PATH`, which must exist.
2. `AI6_CONFIG`, which must exist.
3. `ai6.cfg` in the user's configuration directory: `$XDG_CONFIG_HOME/ai6`, `%APPDATA%\ai6` on
   Windows, else `~/.config/ai6`.
4. `/etc/ai6/ai6.cfg`, `%ProgramData%\ai6\ai6.cfg` on Windows.

`ai6 config path` prints the file in use, or `none (defaults)`.

A relative path in the file is relative to the file's directory. A key nobody knows is refused by
every program, naming it, in any section but `[oo]`, which only Outer Office reads and judges. Each
program says when a key it needs is missing: `universal-exports` needs `[unex] public_origin` and
`station_token`, and nothing else does, unless its `listen` is loopback (the default): then it makes the
token itself in its state directory and takes `http://<listen>` as the origin. A command-line flag beats the file, which beats the
default; the only environment variables are `AI6_CONFIG` and the ones a secret reference names.

### Formats

A file's extension chooses its format: `.toml`, `.json`, `.yaml` or `.yml`. A `.cfg` file names
its format on its first line:

- `#!json`, `#!yaml` (or `#!yml`) and `#!toml` name the format by the line's last word, after
  any `/` (so `#!/usr/bin/env yaml` is YAML), ignoring case and leading dots. The line itself
  is not part of the document.
- A document starting `%YAML` is YAML.
- Anything else is TOML. Nothing is guessed from the content: a `.cfg` starting `{` is TOML,
  and fails as TOML.
- A name no format answers to is an error that lists `json`, `toml` and `yaml`.

The provider's family files follow the same rules. Every format becomes one value before a
type reads it, so a refusal is the same in each: it names the key or the position and never
quotes the document. A repeated key is refused in every format. A YAML plain scalar has its
type before the setting is asked, so `n`, `yes` or `123` in a text setting is refused; quote it.

Outer Office reads `ai6.cfg` by the same rules, in one reader that a list of documents holds to what the Rust reader makes of them, and shows a record as `cfg` (TOML unless its first line names another format), TOML, JSON or YAML.

### Secrets

A password or token is never a value the file has to hold. It is a secret reference, the
same shape everywhere AI6 takes one: a [secret provider](agents.md#secret-providers), the secret's
`key` there and whatever further fields that provider declares, flat beside them.

```toml
password = { provider = "file", key = "db-password" }     # a file; one trailing newline is dropped
password = { provider = "env", key = "AI6_DB_PASSWORD" }  # an environment variable
password = { provider = "inline", value = "the value" }   # inline
```

`file`, `env` and `inline` are built in, and they are the only providers this file can name: it is
read before any provider library loads, and before the configuration provider that holds
`[secret.<name>]` and `[secret_provider.<name>]` records. A relative `file` key is relative to this
file.

A file is the strongest form. A variable is inherited by every process the reader starts, and an
inline value is copied and committed with the file, so both are outside the shipped `default` policy
(its `bootstrap` rules): `ai6 config check` lists them, and so does the Station's check-in, as findings
of its `settings`, as it does a limit above its default ([Limits](#limits-the-registry-record)). They are allowed. A secret's value never appears in a message, a log or
`Debug` output.

### What it holds

```toml
[provider]                            # shared: where the configuration provider is
location = "."                        # a directory, sqlite:PATH or postgres://...
password = { provider = "file", key = "db-password" }   # when a SQL location gives none
poll = 5                              # seconds between checks for changes; 0 turns reloading off
retry_first = 1                       # seconds before opening again at start, and retry_factor,
                                      # retry_longest, retry_for: see Opening at start below

[registry]                            # shared: where the Registry is and how it opens
location = "postgres://db/ai6"        # default: the provider's database when it is SQL,
                                      # else registry/ in the reading program's state directory
password = { provider = "file", key = "db-password" }   # default: the provider's, when the Registry is its database
headquarters_lease = 60               # seconds; also sets the SQL connections' timeouts
sqlite_busy_timeout = 30              # seconds a SQLite connection waits for a lock
pool_size = 2                         # connections of the one database the Registry and the provider share
# statement_timeout, lock_timeout, idle_in_transaction_timeout: seconds, a quarter of headquarters_lease unless set
# checkout_timeout = 0                # seconds a call waits for a free connection; 0 waits as long as it takes

[unex]                                # where Universal Exports is, and how it runs
# Its clients: a Station, ai6ctl and Outer Office.
url = "https://ai6.example"           # its origin; ai6ctl reads this, ca_file and client_cert
ca_file = "enterprise-ca.pem"         # certificate authorities to trust for it, besides the system's; default: the system's alone
client_cert = "auto"                  # ai6ctl: auto, none, a certificate thumbprint or subject query
negotiate = "auto"                    # Outer Office signs in with the computer's Kerberos ticket: auto, after_success or off
# spn = "HTTP/ai6.example"            # the service that ticket is asked for, by ai6ctl and the Windows app; default: HTTP/ and url's host
# Both sides of the Station channel.
station_token = { provider = "file", key = "station-token" }   # a Station publishes with it, and the gateway requires it
# The gateway.
listen = "127.0.0.1:7082"             # loopback, behind the HTTPS reverse proxy
public_origin = "https://ai6.example" # required
proxy_secret = { provider = "file", key = "proxy-secret" }     # what a trusted reverse proxy sends in X-AI6-Proxy-Secret
factor_key = { provider = "file", key = "factor-key" }         # seals one-time code secrets; every gateway sharing a Registry names the same
state_dir = "/var/lib/unex"           # verified provider libraries, pages, and a default Registry
agent_link_identity = { provider = "file", key = "/var/lib/unex/moneypenny/agent-link-identity" }   # the key relays of people's own agents pin
browser_link_identity = { provider = "file", key = "/var/lib/unex/browser-link-identity" }          # the key browsers and Stations pin
pages_key = { provider = "file", key = "/var/lib/unex/pages-key" }                                  # signs page cookies and view tokens (base64 text)

[unex.plugins]                        # the gateway's provider libraries, as [station.plugins]

[unex.access]                         # who is always chief, whatever the access policy says
chief = ["account:root"]              # account:NAME, person:ID or group:NAME

[unex.pages]                          # the pages Moneypenny publishes
dir = "/var/lib/unex/pages"           # where they are kept (default: pages in state_dir)
origin = "https://pages.example.net"  # their own origin; omit to serve them under /pages/ here
listen = "127.0.0.1:7083"             # the loopback listener of that origin

[unex.tls]                            # the gateway serves TLS itself, with no reverse proxy
certificate = "unex.pem"              # its chain, PEM; with key, listen may be any address
key = "unex-key.pem"

[unex.liaison]                        # A2A for agents outside AI6, as Cables (liaison.md)
listen = "0.0.0.0:7084"               # the link listener: wss:// with [unex.tls]; omit for /v1/a2a only
identity = { provider = "file", key = "/var/lib/unex/liaison/identity" }   # the gateway's link key, a secret reference
poll = 1                              # seconds between looks for replies and outgoing Cables

[unex.liaison.peer.acme]              # one peer: a link key, a principal, what it may write to
id = "sha256:…"                       # its peer id; omit for a peer that signs in over HTTP only
principal = "person:acme-bot"         # what it acts as; its cable.send and cable.read decide
addressees = ["agent:G/007", "role:G/coordinator"]
url = "wss://agents.acme.example/link"   # where Liaison dials it for Cables sent to a2a:acme

[station]                             # a Station and the ai6 command
id = "hq-1"                           # default: made up once and kept in the state directory
state_dir = "/var/lib/ai6"            # default: the platform's state directory
listen = "127.0.0.1:7081"

[station.plugins]
paths = ["/usr/lib/ai6"]              # directories or library files to scan for providers; default: the program's own directory and ../lib/ai6 beside it, where they exist
profile = "strict"                    # strict, report or off; default strict with pins, report without

[station.identity]
dir = "/var/lib/ai6"                  # identity.pem, peers/ and sealing.key; default: the state directory

[station.peers]                       # other Stations: where this one listens
listen = "0.0.0.0:7443"               # default: none, and it listens for Stations nowhere (pairing options live in the station record's [peers])

[station.node]                        # this host's Bohío node: what the Registry cannot change
headquarters = ["hq-1"]               # when any is named, the only Stations this node accepts as Headquarters; default none named
headquarters_any = true               # with none named, every Station a pinned root certified --headquarters that holds the lease is Headquarters here; default true
in_process = false                    # `ai6 serve` serves this node too unless a running `ai6 theater serve` holds it; default true (the node links to Universal Exports and opens no port); false: no node, node key or record

[station.secrets]
dir = "secrets"                       # where loadout secret files are read; default secrets/ beside this file

[oo.appearance]                       # Outer Office: below
look = "office"
mode = "system"
```

A Station publishes when the file has both `[unex] url` and `station_token`; a `url` alone is for
`ai6ctl` and Outer Office. The Station's `[unex] station_token` and the gateway's are one value, so a
host running both names it once.

With no `station_token`, a gateway whose `listen` is loopback makes one: a file `station-token` in its
state directory, with no access but its owner's (32 random bytes as 64 hex digits, never
printed). A Station of the same user on the same host, with no `station_token` of its own, reads that file
and publishes to `[unex] url`, else to `http://<listen>`; one that finds the file open to other users
does not read it. On that first start the gateway also takes `http://<listen>` as its public origin when
`public_origin` is unset, makes the link and page keys it would otherwise stop for, and signs the
host's own accounts in (`coqui_access_system`) with the account that runs it as chief, when the `unex`
record names no way to sign in and the library is found. A listener beyond loopback gets none of this:
`public_origin` and `station_token` are required, the keys must exist (`config make-keys`), and
`config check` fails for each one missing. `config check` changes nothing: it says which of these a start
would make.

Universal Exports' certificate must chain to a root the operating system trusts (its certificate store, where a company's own authority is installed) unless `[unex] ca_file` names a PEM
file of more authorities to trust. They are added to the system's roots, for every request of the
Station and of `ai6ctl` to Universal Exports. Every outbound request of AI6 (the Station, `ai6ctl`, the Sources) goes by the system's proxy settings (a PAC script, the proxy's login, `HTTPS_PROXY` and `NO_PROXY`) and trusts the system's store; with `ca_file` set the chain is checked against the roots the system lists and those authorities. A relative path is beside this file. A file that
cannot be read, holds no certificate or holds a broken one stops `ai6 serve` at start, naming the
path, with or without a `station_token`. A set `ca_file` is reported: more authorities can
vouch for the gateway. A harness Moneypenny runs reaches the gateway's MCP endpoint on its own TLS
stack, which does not read this file.

The provider's location defaults to the directory holding `ai6.cfg`, else the user's
configuration directory. The platform's state directory is `%LOCALAPPDATA%\AI6` on Windows,
else `$XDG_STATE_HOME/AI6` or `~/.local/state/AI6`.

`ai6 serve` takes these flags over the file: `--config`, `--provider`, `--registry`,
`--state-dir`, `--station`, `--listen`, `--plugin-path` (adds to `[station.plugins] paths`) and
`--plugin-profile`. A `--plugin-path` is a path of your own, so with one the program's own directories are not scanned. `ai6 identity`, `peer`, `sleeper`, `quarantine`, `theater provision`,
`theater serve`, `theater grant`, `theater grants` and `config` take `--config`. The bootstrap file is read at start only.

`[unex.pages] origin` names a second listener that holds only page routes (no `/v1`); the API
listener then serves none. Pages on the API's own origin are by design and log nothing. A
page is sandboxed either way (a CSP `sandbox` without `allow-same-origin`, so it is an opaque
origin that cannot read the app's token or storage), but on the API's origin the address bar
shows the app's host, so a page can draw a faithful Outer Office sign-in; a separate origin
shows another host. Quotas and options are the roster's `[assistant.pages]`
([Moneypenny's limits](#moneypennys-limits)).

`universal-exports` takes `--config`, `--provider`, `--registry`, `--listen`,
`--public-origin`, `--plugin-path` and `--plugin-profile` over the file.

### Limits: the `registry` record

How much the Registry keeps and accepts, and how much of a document the configuration
provider reads, are not bootstrap settings: they are the `registry` record of the configuration
provider, a singleton that applies to every Station and to Universal Exports. A Registry opens
with the built-in defaults, reads the record at start, and applies each later revision at the
next poll (`[provider] poll`), with no restart. A lower limit refuses what is written after it and
removes nothing already stored. A record that tightens `provider.loadout_bytes` or
`provider.access_policy_bytes` below what the loadout or access records already hold is refused when
it is saved, because the provider could no longer read them.

It is edited like the other families: Outer Office's Roster page (Registry limits), `ai6ctl edit
registry settings` or `ai6ctl set registry settings limits.runs.records=50000`, and the gateway's
`/v1/user/roster/registry` routes, under `config.read` and `config.manage` on `config:registry`. A
write is audited with the revision it made. A limit above its default is reported against the policy in force (the `registry` section of [Policies](#policies-the-policies-record)) when it is
applied. An `ai6.cfg` that still holds `[registry.limits]` or the `[provider]` keys `loadout_bytes`,
`loadout_value_chars`, `access_policy_bytes` or `replace_retry` is refused at start, naming this
record.

The tables on this page are generated from the settings' own declarations, so they cannot
disagree with them; `ai6 config schema record.registry` prints the same as JSON Schema. A count or
size is a whole number; `null`, or the string `"none"` in TOML, which has no
null, takes the bound away. A number of seconds may be fractional. Only nonsense is refused:
a negative number, or a word other than `none`. A value above its default (larger, or
no bound) is reported when the record is applied, as a finding of the policy in force:
`outside policy "default": registry limits.runs.records is .... The policy default expects at most 100000. Set in the install layer. Note: Run records: ...`

A document that sets the record (`ai6ctl apply -f limits.toml`), with only the keys it changes:

```toml
[registry.provider]
loadout_bytes = 2097152               # a larger loadout document; reported against the policy

[registry.limits.runs]
records = 50000

[registry.limits.audit]
records = "none"                      # keep every audit record; reported against the policy
```

What stays in `ai6.cfg` is how to reach the Registry: `[registry] location`, `password`,
`headquarters_lease`, `sqlite_busy_timeout`, `pool_size`, `statement_timeout`, `lock_timeout`,
`idle_in_transaction_timeout` and `checkout_timeout`. A Station whose Registry and configuration
provider name one database opens it once and shares its connections.

A SQLite file that AI6 makes is readable by its own user alone on Unix (mode `0600`), so a Station, Universal Exports and
the `ai6` command that share one run as the same user. The permissions of a file that is there stay as they are.

### Policies: the `policies` record

A setting is compared against the policy the person chose, never against AI6's opinion of it. A
policy is named data: rules per section, each a key, what it may hold (`equal`, `within`,
`one_of`, `at_least`, `at_most`, `subset_of`, `items_equal`, `required`, `absent`, `arms`, or `any`
to drop an inherited rule), what a value outside it asks for (`on_unmet`, `report` or `refuse`;
`report` when left out) and an optional `note` in the person's words. `at_least` and `at_most`
compare along the setting's declared rank: for a count, a size or a time limit a smaller value ranks
higher and a lifted bound (`none`) ranks lowest, so `at_least = "8"` holds for 8 or fewer, bounded.

A credential written as a value in the settings of a provider a record chose (a `secret_provider` record's, an
Operation's Source, a Theater's transport, an Agent's `handler_settings`, also a route's) is a fact of the default
policy, `records.inline_credentials`: the finding names the record and the setting (`agent.coder.handler_settings.api_key`),
never the text. What to do: store the text as a secret, write `{ secret = "<name>" }` in its place and write the record
again. The gateway does not move such a text into a sealed secret on its own (a pool's accounts have that move; these
records' shapes have no place for the reference the move would leave), and no command clears the text from the older
versions of a record the history kept: they hold it until the history is pruned, and are shown with it hidden. A setting
counts when its name says it holds a credential (`password`, `passphrase`, `secret`, `token`, `api_key`, `private_key`) and
is a text; a name that says it names a file, a variable or another secret (`_file`, `_path`, `_env`, `_name`, `_ref`,
`_var`) does not.

Three layers hold policies. The **install** ships the policies `default` (the lists and refusals AI6
makes, as rules, with their explanations as their notes), `attended` (the default plus
the choices for a person who wants to be asked: [what it changes](profiles.md)) and `open` (no rules), and the install's limits, empty as this repository ships it. The **system file**
is `policies.cfg` beside
`ai6.cfg` or `unex.cfg`, or the file the bootstrap key `policies_file` names; it holds only
`[limits.<section>]` tables, in any format a bootstrap file may be written in, and is read at start
and again when its modification time changes. The **record** is the `policies` record of the
Registry, a global singleton edited like the other families (`config.manage` on `config:policies`):
`use` names the policy in use (`default` when left out) and `policy.<name>` holds the person's own.

```toml
# policies (the Registry holds it as the one `policies` record)
use = "lab"

[policy.lab]
from = "default"                          # these rules over `default`'s, the later winning per key
description = "Our lab Stations"

[policy.lab.rules.station]
"peers.pin" = { expect = "equal", value = "false", note = "a PIN is a short secret" }
"peers.pin_attempts" = { expect = "any" }     # drops the inherited rule
```

Only `limits` bind: a rule a layer's limits hold with `on_unmet = "refuse"` fixes its key, and a
record that writes a rule there is refused naming the layer
(`policies.policy.lab.rules.station."peers.pin" is held by the system file's limits`). A `report`
limit, and every rule of a shipped policy, is a default the record replaces. A recorded policy named
like a shipped one replaces it; one that derives from its own name derives from the shipped one. A
`use` or `from` that names no policy, a loop of `from`, a section that names nothing, and a rule its
section's keys cannot hold are refused when the record is written.

A rule is written at a section: a record family (`station`, `unex`, `registry`, `roster`, `cables`,
`assistant`, `compartment`, `review`, `tls`, `operation`, `pool` and `theater`), one record of it
(`operation:G`) or one Station's copy (`operation:G@alpha`), a provider's own settings
(`provider:agent/acp`, `provider:agent/claude`, `provider:agent/codex`,
`provider:agent/antigravity`), the bootstrap files (`bootstrap`, `unex_bootstrap`), the plugin scan
(`plugin_scan`), Outer Office's settings (`oo`) or `facts`: what AI6 computes from several
settings, or from a setting and the machine (the secrets a Station reads from outside its secrets
directory, the Operations whose Missions reach the web, whether Moneypenny's allowance runs her on an
elevated Station). A fact that is a list is judged with `items_equal`; `default` expects none.
`default` holds the rules the lists of settings outside their defaults were made from.
A fact only a moment knows is judged when it comes: `facts.address.has_login`,
`facts.peer.*`, `facts.handler.clearance_unknown` (a handler whose provider was built before it
could be asked whether it holds a Run to the clearance) and `facts.charge.keeper_clearance`
(refused by `default`), `facts.charge.keeper_holds_elsewhere` (an Agent that keeps an Operation's charge at `00` without being posted to that Operation alone, reported by `default`), and `facts.runner.other_build`
([a runner of another build](theaters.md#the-field-runner), reported by `default`) and
`facts.route.ambient_login` ([a route with no account](agents.md#routes) that runs on the login its
harness keeps for the Station's user, reported by `default`). A policy refuses either by `on_unmet =
"refuse"` at its key.

<!-- schema:record.policies:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `use` | `default` | **Policy in use.** The policy in use, shipped or one of `policy`. Default: `default`. |
| `policy` | none | **Policies.** The person's own policies, by name. One named like a shipped policy replaces it. |
<!-- schema:record.policies:end -->

### The prompt cache: the `cache` record

How long each kind of Run asks its harness to keep the model's prompt cache is the `cache` record, a
singleton that applies to every Station, with a Station's own record over it as for the `station`
record. A Station reads each revision at its next poll and launches the Runs after it by the new
values; a Run already running keeps the lifetime it started with. It is edited like the other
families (Outer Office's System settings page, `ai6ctl edit cache settings`, the gateway's
`/v1/user/roster/cache` routes under `config.read` and `config.manage` on `config:cache`).

| Key | Kind of Run | Default |
| --- | --- | --- |
| `mission` | a Mission's Run | `short` |
| `sleeper` | a Run of a Sleeper's window | `short` |
| `review` | a Run reviewing a Mission's plan or output | `short` |
| `charge` | a charge's turn, and its triage Agent's | unset: follows how often the charge wakes |
| `assistant` | Moneypenny's conversation | `long` |
| `charge_long_from` | seconds: a charge waking at least this often asks for `long` | 300 |
| `charge_long_to` | seconds: a charge waking less often than this asks for `short` | 3300 |

A value is `default` (the harness's own choice, which on a Claude Code subscription is the 1-hour
cache), `off`, `short` (about five minutes) or `long` (about an hour). The short cache is written at
1.25 times the input price and the long one at 2 times, and the long one pays back only when a later
request reads it inside the hour, which a one-shot Run or a Mission that works for minutes at a time
never does; Moneypenny's person writes again inside the hour. A charge that wakes more often than
`charge_long_from` reads the short cache on every turn, one that wakes between the two values reads
the long cache at least once per write, and one that wakes less often than `charge_long_to` writes a
cache nothing reads. Which interval counts is the one that applies to the charge at that moment:
`wake_every` while its area has open work, `wake_every_idle` otherwise (`none` asks for `short`).

Claude Code gets the lifetime as `CLAUDE_CODE_PROMPT_CACHE_TTL` and
`CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL` (`5m` or `1h`), `off` as `DISABLE_PROMPT_CACHING`, and
`default` sets nothing; a value the Agent's own `env` sets wins. Codex has no control for it and
ignores the hint. No setting here reaches what a Run may do, so none needs a trust confirmation; a `mission`,
`sleeper`, `review` or `charge` value other than the default costs more per cache write, and is
logged when the record is applied (`cache.mission = long (default short)`).

The Mission's usage read (`usage` of the Mission on the board) records each Run's `kind`, the
`lifetime` asked for and its `hit_permille`, the share of its prompt tokens the cache served
(`cache_read` over `input`, `cache_read` and `cache_write`, in thousandths), and the same by kind
under `kinds`. It records what AI6 asked for, not what the harness wrote: the provider's report has
no split of the cache write by lifetime. A charge's and Moneypenny's Runs write no Mission ledger.

#### Importing what an `ai6.cfg` set

A deployment that set these limits in `ai6.cfg` moves them once. Copy each `[registry.limits.*]` table
unchanged into a document and move the `[provider]` keys `loadout_bytes`, `loadout_value_chars`,
`access_policy_bytes` and `replace_retry` under `[registry.provider]`. Remove all of them from `ai6.cfg`
(a build that finds one refuses to start), deploy, and apply the document with a person's token
(`ai6ctl apply -f limits.toml`): until then the Registry runs on the defaults, and it takes the record
at the next poll. A host that set none has nothing to import.

`[provider]`:

<!-- schema:provider:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `location` | see meaning | **Where the configuration provider is.** A configuration directory, `sqlite:PATH` or a `postgres://` URL. Default: `ai6.db` beside the bootstrap file, or the directory holding that file when it holds records or what may be one; with no such file, the same in the user's configuration directory. |
| `password` | none | **Database password.** The database password, when the location needs one and gives none. |
| `poll` | 5 | **Between checks for changes.** Seconds between checks for changes; 0 turns reloading off. |
| `retry_first` | 1 | **First wait before opening again.** Seconds before the first new attempt to open the configuration provider or the Registry at start, when one cannot be reached. 0 tries again at once. |
| `retry_factor` | 2 | **Growth of the wait between attempts.** What each wait is multiplied by after a failed attempt. |
| `retry_longest` | 60 | **Longest wait between attempts.** Seconds the wait stops growing at. |
| `retry_for` | see meaning | **How long to keep trying to open.** Seconds to keep trying from the first failure before the Station exits with the last error; 0 exits at the first failure. Default: none, and it tries until it opens or is stopped. A refusal retrying cannot fix (a malformed location, a failed certificate check, a wrong password) exits at once whatever this says. |
<!-- schema:provider:end -->

#### Opening at start

`ai6 serve` opens the configuration provider and then the Registry. When a SQL one cannot be
reached for now (its host name does not resolve, the connection is refused or dropped, the server is
starting up or full), the Station says so on standard error with the reason and the wait, waits, and
tries again: the first wait is `retry_first`, each is `retry_factor` times the one before, and none is
longer than `retry_longest`. It tries until the database opens or the Station is stopped; `retry_for`
sets how many seconds from the first failure it keeps trying before it exits with the last error, and
`retry_for = 0` exits at the first. These are bootstrap settings because the database cannot hold the
settings that reach it. A refusal that waiting cannot fix still exits at once with its reason: a
malformed location, a certificate that does not verify, a wrong password or a missing database
right.

`[registry]`:

<!-- schema:registry:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `location` | see meaning | **Where the Registry is.** A directory, `sqlite:PATH` or a `postgres://` URL. Default: the provider's database when the provider is SQL, else `registry` in the reading program's state directory. |
| `password` | see meaning | **Database password.** The database password, when the location needs one and gives none. Default: the provider's, when the Registry is the provider's database. |
| `headquarters_lease` | 60 | **Headquarters lease.** Seconds the Headquarters lease lasts between renewals; a PostgreSQL statement, lock wait and idle transaction end after a quarter of it, a connection attempt after a sixth. |
| `sqlite_busy_timeout` | 30 | **SQLite lock wait.** Seconds a SQLite connection waits for another's lock. |
| `pool_size` | 2 | **Database connections.** Connections one database keeps, at least 1. The Registry and the configuration provider share the database when their locations name the same one. |
| `statement_timeout` | see meaning | **Longest statement.** Seconds a PostgreSQL statement may run. Default: a quarter of the Headquarters lease. |
| `lock_timeout` | see meaning | **Longest wait for a lock.** Seconds a PostgreSQL statement waits for a lock. Default: a quarter of the Headquarters lease. |
| `idle_in_transaction_timeout` | see meaning | **Longest idle transaction.** Seconds PostgreSQL leaves a transaction open and idle. Default: a quarter of the Headquarters lease. |
| `checkout_timeout` | 0 | **Longest wait for a connection.** Seconds a call waits for a free connection; 0 waits as long as it takes. |
<!-- schema:registry:end -->

`[registry.provider]` is the record's table for the configuration provider's own reads.

<!-- schema:record.registry.provider:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `loadout_bytes` | 1 MiB | **Loadout document.** Bytes of the compact JSON loadout document (`loadout`, `sandbox`, `mcp`, `overlay`, `secret`, `secret_provider` and `pool` records together). |
| `loadout_value_chars` | 4,096 | **One loadout value, in characters.** Characters of one text value in a loadout document. |
| `access_policy_bytes` | 1 MiB | **Access policy.** Bytes of the compact JSON access policy (the `access` record). |
| `replace_retry` | 2 | **Wait for a reader of a family file.** Seconds a directory provider's replacement of a family file waits for a reader that has the file open. |
<!-- schema:record.registry.provider:end -->

Each `[registry.limits.*]` table bounds one record family. A Station's
`max_concurrent_missions` setting is refused past `[registry.limits.stations]
mission_capacity`. A logbook's whole size follows from its four keys.

`[registry.limits.accounts]`

<!-- schema:record.registry.limits.accounts:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `record_bytes` | 256 KiB | **Largest account record.** Bytes of one account's record. |
| `claims` | 1,024 | **Live claims per account.** Live claims on one account in a Registry of files; past it the oldest is dropped. A database keeps every claim as a seat and holds no such bound. |
| `windows` | 8 | **Quota windows per account.** Quota windows kept per account. |
| `kept_days` | 8 | **Days of token counts per account.** Days of token counts kept per account. |
| `sealed_bytes` | 4 MiB | **Largest sealed value.** Bytes of one sealed value's record, every Station's copy together. |
<!-- schema:record.registry.limits.accounts:end -->

`[registry.limits.agents]`

<!-- schema:record.registry.limits.agents:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `record_bytes` | 1 MiB | **Largest Agent record.** Bytes of one Agent record. |
| `operations` | 128 | **Operations per Agent record.** Operations one Agent record tallies. |
| `clearances` | 8 | **Clearances per Operation of an Agent record.** Clearances one Operation of an Agent record tallies. |
| `counted` | 256 | **Mission outcomes remembered per Agent.** Mission outcomes remembered per Agent, so a repeated report is counted once. |
| `model_history` | 16 | Model changes kept per Agent. |
| `key_bytes` | 512 | **Longest outcome report key.** Bytes of an outcome report's key. |
| `agent_bytes` | 256 | **Longest Agent, Operation or model in a report.** Bytes of an outcome report's Agent, Operation and model. |
<!-- schema:record.registry.limits.agents:end -->

`[registry.limits.agent_roles]`

<!-- schema:record.registry.limits.agent_roles:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `record_bytes` | 32 KiB | **Largest Agent role record.** Bytes of one Agent role record. |
| `records` | 256 | Agent roles per Operation. |
<!-- schema:record.registry.limits.agent_roles:end -->

`[registry.limits.approvals]`

<!-- schema:record.registry.limits.approvals:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `record_bytes` | 128 KiB | **Largest approval record.** Bytes of one approval record. |
| `pending` | 1,000 | Pending approval requests. |
| `class_authorizations` | 1,000 | Class authorizations. |
| `mission_requests` | 64 | **Requests per Mission.** Requests one Mission may have. |
| `reason_bytes` | 2 KiB | **Longest request reason.** Bytes of a request's reason. |
| `note_bytes` | 1 KiB | **Longest decision note.** Bytes of a decision's note. |
| `signer_bytes` | 256 | **Longest signer name.** Bytes of a signer's name. |
| `idempotency_key_bytes` | 256 | **Longest idempotency key.** Bytes of a request's idempotency key. |
| `class_entries` | 64 | **Entries per class authorization.** Step kinds, Agents, roles and proposed roles each class authorization may name. |
| `pattern_bytes` | 256 | **Longest target pattern.** Bytes of a class authorization's target pattern. |
| `name_bytes` | 128 | **Longest name in a class authorization.** Bytes of each Agent or role a class authorization names. |
| `expired_listed` | 200 | **Expired requests listed.** Expired requests one list shows, the newest first. |
| `links` | 8 | **Links per request.** Links one request may carry. |
| `link_label_bytes` | 128 | **Longest link label.** Bytes of a link's label. |
| `link_url_bytes` | 1 KiB | **Longest link address.** Bytes of a link's address. |
| `thread_bytes` | 64 KiB | **Longest thread on a request.** Bytes of what a person and the Agent say on one request, all its messages together. |
| `options` | 5 | **Options per request.** Options one request may offer. |
| `form_fields` | 32 | **Form fields per request.** Fields one request's form may ask. |
<!-- schema:record.registry.limits.approvals:end -->

`[registry.limits.assistant_log]`: Moneypenny's conversation log. How long it is kept, and how
much, is `[assistant.gateway] log_age` and `log_bytes` ([Moneypenny](assistant.md#her-conversation-log)).

<!-- schema:record.registry.limits.assistant_log:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `entry_bytes` | 1 MiB | **Largest log entry.** Bytes of one entry of the log; a longer one is kept without its data and with its text cut, and says how large it was. |
<!-- schema:record.registry.limits.assistant_log:end -->

`[registry.limits.audit]`

<!-- schema:record.registry.limits.audit:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `record_bytes` | 16 KiB | **Largest audit record.** Bytes of one audit record. |
| `records` | 10,000 | Audit records kept. |
| `results` | 500 | **Most records in one listing.** Records one listing may ask for. |
| `retention` | 7,776,000 (90 days) | **Keep audit records for.** Seconds an audit record is kept: writing a record removes those older than this before it. Null keeps every record, and a log past `records` is then read as its newest ones. |
<!-- schema:record.registry.limits.audit:end -->

`[registry.limits.briefs]`

<!-- schema:record.registry.limits.briefs:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `record_bytes` | 1 MiB | **Largest brief.** Bytes of one brief. |
| `records` | 1,000 | Queued briefs. |
| `provenance_bytes` | 16 KiB | **Longest brief provenance.** Bytes of a brief's provenance. |
| `handle_bytes` | 120 | **Longest Mission handle.** Bytes of a Mission's handle: a longer one AI6 gives keeps its start and adds a short hash, and a rename to a longer one is refused. It names a Git branch, so it stays under 240 bytes whatever this says. |
| `cancel_settle_after` | 300 | **Settle an unconfirmed cancel after.** Seconds after a cancel was asked for before the Headquarters Station settles a claimed brief its Station has not finished: filed as failed, its lease released. |
<!-- schema:record.registry.limits.briefs:end -->

`[registry.limits.cables]`

<!-- schema:record.registry.limits.cables:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `record_bytes` | 2 MiB | **Largest Cable record.** Bytes of one Cable record. |
| `records` | 10,000 | **Cable records kept.** Cable records the Registry holds. |
| `body_bytes` | 16 KiB | **Longest Cable body.** UTF-8 bytes of a Cable's body the Registry stores. |
| `max_ttl` | 86,400 (a day) | **Longest a Cable lives.** Seconds a Cable the Registry stores may live. |
| `keep_expired` | 604,800 (7 days) | **Keep expired Cables for.** Seconds an expired Cable is kept: storing a Cable removes, with its recipients, each one that expired more than this before the new Cable was sent, but not one that a Cable still kept replies to. A Cable removed is no longer found by its sender's retry key. Null keeps every expired Cable. |
| `page` | 1,000 | **Cables in one read.** Cables one read of an inbox or of the held Cables takes. |
<!-- schema:record.registry.limits.cables:end -->

What a Station's relay accepts from a sender is the `cables` record's
([Families](#families)); the Registry's bounds above apply to what is stored, whoever wrote
it.

`[registry.limits.clearance]`

<!-- schema:record.registry.limits.clearance:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `record_bytes` | 16 KiB | **Largest clearance grant.** Bytes of one clearance grant. |
| `grants` | 10,000 | Clearance grants. |
| `text_bytes` | 512 | **Longest signer, approval, model or reason.** Bytes of a grant's signer, approval, model and reason. |
<!-- schema:record.registry.limits.clearance:end -->

`[registry.limits.contexts]`: each Run's harness context.

<!-- schema:record.registry.limits.contexts:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `context_bytes` | 8 MiB | **Largest Run context.** Bytes of one Run's context kept; a longer one keeps its newest part and says how large it was. |
| `records` | 2,000 | **Run contexts kept.** Run contexts kept; the oldest filed go first. |
<!-- schema:record.registry.limits.contexts:end -->

`[registry.limits.ledgers]`: each Mission's Run ledger.

<!-- schema:record.registry.limits.ledgers:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `ledger_bytes` | 64 MiB | **Largest Run ledger.** Bytes of one Mission's ledger kept; past it the oldest turns go, from a turn's start, so what stays is still a history a reader accepts. |
| `ledgers` | 2,000 | **Run ledgers kept.** Ledgers kept; the one written to longest ago goes first. |
| `line_bytes` | 1 MiB | **Largest ledger line.** Bytes of one ledger line; a longer one is cut to a note saying how long it was. |
<!-- schema:record.registry.limits.ledgers:end -->

`[registry.limits.files]`: how long the file Registry waits. The SQL Registry ignores it.

<!-- schema:record.registry.limits.files:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `rename_retry` | 2 | **Retry replacing a held file for.** Seconds a record write retries replacing a file another process holds open. |
| `lock_wait` | 30 | **Wait for the directory lock.** Seconds a write waits for the Registry's directory lock. |
<!-- schema:record.registry.limits.files:end -->

`[registry.limits.held]`: A held record may be 64 KiB, room for its verdict, larger than a brief's `[registry.limits.briefs] record_bytes`.

<!-- schema:record.registry.limits.held:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `per_operation` | 1,000 | **Held briefs per Operation.** Briefs one Operation may hold. |
| `records` | 10,000 | **Held briefs in all.** Briefs held across the Registry. |
| `results` | 500 | **Most held briefs in one listing.** Held briefs one listing may ask for. |
| `clearance_bytes` | 4 KiB | **Largest stored clearance.** Bytes of a stored clearance, the finding kinds a brief was released from. |
| `reason_bytes` | 1 KiB | **Longest refusal reason.** Bytes of the reason a held brief is refused for. |
| `actor_bytes` | 256 | **Longest name of who decided.** Bytes of who released or refused a held brief. |
<!-- schema:record.registry.limits.held:end -->

`[registry.limits.logbook]`: A whole logbook's size is bounded by these four.

<!-- schema:record.registry.limits.logbook:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `entries` | 20 | **Reports per logbook.** Reports kept per logbook, and handed to the next round. |
| `summary_bytes` | 4 KiB | **Longest report summary.** Bytes of a report's summary. |
| `findings` | 32 | Findings per report. |
| `finding_bytes` | 1 KiB | **Longest finding.** Bytes of one finding. |
<!-- schema:record.registry.limits.logbook:end -->

`[registry.limits.proposals]`

<!-- schema:record.registry.limits.proposals:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `record_bytes` | 1 MiB | **Largest Mission proposal.** Bytes of one Mission proposal. |
| `records` | 1,000 | **Pending proposals per Operation.** Pending Mission proposals per Operation. |
| `results` | 500 | **Most proposals in one listing.** Proposals one listing may ask for. |
| `idempotency_key_bytes` | 256 | **Longest idempotency key.** Bytes of a proposal's idempotency key. |
<!-- schema:record.registry.limits.proposals:end -->

`[registry.limits.quarantine]`

<!-- schema:record.registry.limits.quarantine:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `record_bytes` | 16 KiB | **Largest quarantine record.** Bytes of one quarantine record. |
| `records` | 10,000 | Quarantine records. |
| `incidents` | 256 | **Incidents per Agent.** Incidents kept per Agent. |
| `keep_incidents` | 604,800 (7 days) | **Keep an incident for.** Seconds an incident is kept. |
<!-- schema:record.registry.limits.quarantine:end -->

`[registry.limits.reports]` ([Reports](reports.md))

<!-- schema:record.registry.limits.reports:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `record_bytes` | 2 MiB | **Largest Report.** Bytes of one Report record. |
| `reports` | 100,000 | Reports kept. |
| `text_bytes` | 16 KiB | **Longest Report text.** Bytes of a Report's text. |
| `knowledge_text_bytes` | 256 KiB | **Longest knowledge text.** Bytes of the text of a memory, tradecraft, a rule or a contact. |
| `name_bytes` | 256 | **Longest title or name.** Bytes of a Report's kind and title, and of each name on it: filer, links, compartments. |
| `links` | 64 | **Links on a Report.** Links on one Report. |
| `page` | 1,000 | **Reports in one list.** Reports one list returns. |
| `per_run` | 20 | **Reports per Run in the window.** Reports one Agent Run may file in the window. |
| `per_operation` | 200 | **Agent Reports per scope in the window.** Reports Agents together may file against one scope in the window. |
| `window` | 3,600 | **Rate window.** Seconds the two counts above look back over. |
| `keep_closed` | none | **Keep a closed Report for.** Seconds a closed Report is kept; `null` keeps it for good. |
| `versions` | 8 | **Prior revisions of a Report.** Prior revisions kept of one Report; forgetting a memory removes them. `0` keeps none. |
| `summary_bytes` | 1 KiB | **Longest Report summary.** Bytes of a Report's one-line summary. |
| `topics` | 16 | **Topics on a Report.** Topics on one Report, each at most `name_bytes`. |
| `scope_entries` | 1,024 | **Standing Reports in a scope.** Standing Reports of the known kinds (memory, tradecraft, rule, contact) in one scope. |
| `scope_bytes` | 8 MiB | **All the standing Reports of a scope.** Bytes of every standing known-kind Report's title, summary and text in one scope. |
| `proposals` | 64 | **Proposals waiting in a scope.** Proposals (open Reports of a known kind) waiting in one scope. |
| `index_bytes` | 512 KiB | **Words of a Report in the text index.** Bytes of a Report's distinct words a database's text index holds. A word past it is found only by a search that matched another word of the Report, and PostgreSQL refuses an index of 1 MiB or more for one Report. |
| `search_results` | 50 | **Reports a search answers.** Reports one search answers. |
| `query_bytes` | 4 KiB | **Longest search.** Bytes of what one search asks for. |
<!-- schema:record.registry.limits.reports:end -->

`[registry.limits.runs]`

<!-- schema:record.registry.limits.runs:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `record_bytes` | 64 KiB | **Largest Run record.** Bytes of one Run record. |
| `records` | 100,000 | Run records. |
| `id_bytes` | 128 | **Longest Run ID.** Bytes of a Run ID. |
| `exposures` | 32 | **Exposures per Run.** Exposures recorded per Run. |
| `exposure_source_bytes` | 128 | **Longest exposure source.** Bytes of an exposure's source. |
| `recent_events` | 20 | **Recent event lines per Run.** Recent event lines kept per Run. |
| `recent_event_chars` | 300 | **Longest recent event line.** Characters kept of each recent event line and of a lost Run's reason. |
| `exposure_sources` | 32 | **Sources of exposure per brief.** Sources of exposure one Run's brief records; the rest are not kept. |
| `final_report_bytes` | 64 KiB | **Longest final report.** Bytes kept of an Agent's final message for its Mission's outcome; a longer one is cut and says so. |
| `verdict_note_bytes` | 4 KiB | **Longest verdict note.** Bytes of the note a person gives with a verdict on a Mission's outcome. |
| `amendment_bytes` | 8 KiB | **Longest redispatch amendment.** Bytes of what a redispatch adds to the next run's task. |
| `deliverables` | 32 | **Deliverables per attempt.** Deliverables kept on one run. |
| `evidence_entries` | 64 | **Probe findings per attempt.** Probe findings kept on one run; the oldest go first. |
| `evidence_detail_chars` | 300 | **Longest probe finding.** Characters kept of a probe finding's detail. |
| `start_entries` | 32 | **Starts per Run.** Starts kept on one Run; the oldest go first. |
| `prompt_excerpt_chars` | 200 | **Longest prompt excerpt.** Characters kept of the prompt a start gave; its whole length and digest are kept too. |
| `refused_audit_window` | 60 | **Audit a Run's refused compartment calls every.** Seconds between the audit records of one Run's refused compartment calls; the calls refused in between are counted into the next record. `0` writes every one. |
<!-- schema:record.registry.limits.runs:end -->

`[registry.limits.sealed]`: records sealed for one reader, such as a secret or a claim on a Run's prompts.

<!-- schema:record.registry.limits.sealed:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `write_tries` | 8 | **Tries of a sealed write.** Times a write of a sealed record (a secret moved to a new key, a claim on a Run's prompts, an answer, M's epoch) that lost to another writer's is read and tried again, at least 1 (0 is read as 1). Past them the write is refused as changed meanwhile. |
<!-- schema:record.registry.limits.sealed:end -->

`[registry.limits.sleepers]`

<!-- schema:record.registry.limits.sleepers:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `catch_up` | see meaning | **A missed window still fires within.** Seconds a missed window may be late and still fire, once; an older one is skipped and recorded. `none` keeps no limit. Default: the window's own period, the time since the window before it. |
| `prompt_bytes` | 16 KiB | **Longest Sleeper prompt.** Bytes of a Sleeper's prompt. |
| `lookback_days` | 366 | **Days searched back for a window.** Days a schedule is searched back for its latest window. |
| `skipped_events` | 64 | **Skipped windows named one by one.** Skipped windows the timeline names one by one when a later window comes; any older ones are one event. |
| `sweep_items` | 50 | **Source items a sweep brief lists.** Source items a sweep brief lists, oldest change first. The brief says how many it left out, and the next sweep lists them once this one has settled. |
<!-- schema:record.registry.limits.sleepers:end -->

`[registry.limits.issues]`

<!-- schema:record.registry.limits.issues:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `links_per_mission` | 32 | **Linked issues per Mission.** Linked issues one Mission holds at once; unlinked ones do not count. |
| `outbox_records` | 1,000 | **Outbox entries kept.** Outbox entries kept; settled ones are dropped oldest first. |
| `entry_bytes` | 128 KiB | **Largest outbox entry.** Bytes of one outbox entry's text and payload. |
| `replies_per_mission` | 200 | **Stored replies per Mission.** Replies from a linked issue one Mission stores; delivered ones make room first. |
| `reply_bytes` | 64 KiB | **Longest stored reply.** Bytes of one stored reply, cut past it. |
<!-- schema:record.registry.limits.issues:end -->

`[registry.limits.sources]`

<!-- schema:record.registry.limits.sources:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `item_text_bytes` | 64 KiB | **Longest Source item text.** Bytes of a Source item's text. |
| `report_attempts` | 5 | **Tries to report a finished brief.** Times reporting a finished brief to its Source is tried before it is dropped. |
| `name_bytes` | 256 | **Longest name beside a Mission ID.** Bytes of the name a brief shows beside its Mission ID. |
<!-- schema:record.registry.limits.sources:end -->

`[registry.limits.stations]`

<!-- schema:record.registry.limits.stations:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `record_bytes` | 1 MiB | **Largest Station record.** Bytes of one Station record. |
| `records` | 1,000 | Station records. |
| `settings_bytes` | 4 KiB | **Largest Station settings record.** Bytes of a Station's settings record. |
| `mission_capacity` | 1,024 | **Most Missions a Station may run at once.** Missions a Station's settings may let it run at once. |
| `gone_dark_after` | 180 | **A Station goes dark after.** Seconds after its last check-in that a Station counts as dark. |
| `stop_usual` | 900 | **A Station is stopped on purpose for.** Seconds a Station is marked stopped on purpose for when the person or the deploy names no time. Nobody is woken for its silence until then. |
| `stop_longest` | 7,200 | **Longest a Station may be stopped on purpose.** The longest a Station may be marked stopped on purpose. A call for more is refused naming this limit: the mark hides a Station's silence, so its length is bounded. |
| `stop_keeps_work` | 900 | **A stopped Station keeps its Missions for.** Seconds after its lease lapsed that a Mission stays with a Station stopped on purpose. Past them another Station that could do the work takes it over, as when a Station is lost; a Mission no other Station could take stays until the mark ends. `none` keeps every Mission for as long as the mark lasts. |
| `stop_text_bytes` | 512 | **Longest reason for a Station's stop.** Bytes of the reason, and of the name of who set it, in a Station's stop mark. |
| `verifying_gone_after` | 21,600 | **A verifying Mission's Station is gone after.** Seconds after its last check-in that a Station which holds a verifying Mission counts as gone for it: the Headquarters Station then files a Report for a person. The Mission is never failed by it; `none` never reports one, and a Station counts only once it is dark as well. |
| `verifying_report_after` | 86,400 (a day) | **A Mission verifying too long is reported after.** Seconds a Mission may stay verifying, on any Station, before the Headquarters Station files a Report for a person naming it, since when, its Operation's charge's last turn and that charge's Agent. The Mission is never failed by it; `none` never reports one. |
<!-- schema:record.registry.limits.stations:end -->

`[registry.limits.timeline]`

<!-- schema:record.registry.limits.timeline:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `records` | 10,000 | **Events kept.** Events kept; the oldest are dropped past it. |
| `record_bytes` | 8 KiB | **Largest event.** Bytes of one event. |
| `id_bytes` | 128 | **Longest event ID.** Bytes of an event's ID. |
| `name_bytes` | 64 | **Longest kind, action or detail key.** Bytes of an event's kind, action and detail keys. |
| `text_bytes` | 256 | **Longest event text.** Bytes of an event's Operation, Station, Mission, Run, actor and detail values. |
| `detail_entries` | 8 | **Details per event.** Detail entries per event. |
<!-- schema:record.registry.limits.timeline:end -->

`[registry.limits.tokens]`

<!-- schema:record.registry.limits.tokens:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `record_bytes` | 16 KiB | **Largest access token record.** Bytes of one access token record. |
<!-- schema:record.registry.limits.tokens:end -->

`[registry.limits.usage]`

<!-- schema:record.registry.limits.usage:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `ledger_bytes` | 1 MiB | **Largest usage ledger.** Bytes of one Mission's usage ledger. |
| `kept_days` | 8 | Days of usage kept. |
<!-- schema:record.registry.limits.usage:end -->

`[registry.limits.charges]`: each charge's record ([Charges](charges.md)).

<!-- schema:record.registry.limits.charges:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `records` | 1,024 | **Charge records.** Charge records the Registry keeps. |
| `record_bytes` | 1 MiB | **Largest charge record.** Bytes of one charge's record. |
| `logbook` | 100 | **Logbook entries per charge.** Logbook entries kept per charge, and handed to a fresh Run; past it the oldest go. |
| `entry_bytes` | 2 KiB | **Longest logbook entry.** Bytes of one logbook entry's text, or of a control's note; a longer entry is cut. |
| `seen` | 1,024 | **Events remembered per charge.** Events a charge remembers being told of, so it is not told twice; past it the oldest go. |
| `controls` | 32 | **Controls waiting per charge.** Controls waiting for a charge's Station; past it a control is refused. |
<!-- schema:record.registry.limits.charges:end -->

### `ai6ctl`

`ai6ctl` has no file of its own. `--timeout SECONDS` (default 5, fractions allowed, `0` for no
limit) bounds each HTTP request and the control commands take `--poll-interval SECONDS` (default
0.5). Its Universal Exports origin is `--server`, else `UNEX_URL`,
else `[unex] url` of the `ai6.cfg` found as above (`--config` included), else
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

### Outer Office: `[unex]` and `[oo]`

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
is the `unex` record's ([Universal Exports limits](#universal-exports-limits)), and Moneypenny's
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

#### What Outer Office reads from the gateway

The app's own settings are `[oo]`, above. What it offers, orders and names is the gateway's, read
once a person has signed in and again whenever their sign-in is renewed:

| Route | What it answers |
| --- | --- |
| `GET /v1/user/schemas` | Every list of words as one JSON Schema object, a property for each list: the actions of an Operation and of a Station, the states of a Mission, the verdicts, outcomes and likelihoods of a Report, the clearances, the kinds of record and what each is called. A list is an `enum`, with `x-enum-labels` where a person reads something other than the word |
| `GET /v1/user/schemas/{name}` | One list, such as `operation_actions`; `404` for a name it does not have |
| `GET /v1/user/view-catalog` | The [A2UI catalog](assistant.md#views-she-shows) Moneypenny's views are checked against |
| `GET /v1/user/roster/{kind}/schema` | The schema and form of a kind of record |

All of them need a sign-in and no action. The adapters shown on **Your agents** come with
`GET /v1/user/assistant/agent-links`, from `[assistant.own_agent] adapters`.

The app and the gateway may be of different versions. An app older than its gateway shows a word it
does not know as it came: a Mission's state, a record's kind, a component of a view or a kind of
chart (its name and what it was given). In a page link, a tab, a sort order or a state it does not
know leaves the page as it is without one. An app newer than its gateway uses the lists and the
catalog it was built with for whatever the gateway does not serve, as the app's demo mode does.

## Agent handler settings

An Agent's `handler_settings` table in the roster (`agents` family) configures its handler
provider, beside what the `station` record's `[providers.<id>]` table says; they are the handler's own
configuration, so a key its schema does not know is refused, naming the handler and the key. An Agent may set only the keys a handler marks as the Agent's, and the rest of its configuration (the
`executable` of Claude, Codex and Antigravity, their limits) is the `station` record's
`[providers.<id>]`: an Agent that sets one is refused, naming the key as a Station setting. The Codex
handler has no Agent keys. The Claude handler takes `allowed_tools` and
`denied_tools`, lists of Claude Code permission rules that change what a Mission may call: both
empty by default, and a rule that adds to the list is reported ([What a Claude Code
Mission may call](agents.md#what-a-claude-code-mission-may-call)). The Claude handler's `hook_plugin` (off by default;
a Station setting an Agent may not set) loads `coqui-acp`'s hook plugin into each Run whose Claude Code runs on the
handler's own host (a Run placed on a Theater leaves it off and says so), so the reason a turn failed and a turn's
subagents, compactions and model switch reach the Run ledger. A report is advice: a failure it calls a limit moves the Run
to another account only when the turn's own result line bears out its status. Turning it on is reported:
each Run's Claude Code reports turn failures and subagent output to a loopback listener whose token the Run's commands can
read, so a Run can claim a limit and move to another account. The `acp` handler's keys (`command`,
`args`, `env`, `meta`, `model_option`, `effort_option`, `protocol`, `unconfined_desk`, `client_tools` and the
timeouts `initialize_timeout_ms` 20000, `request_timeout_ms` 30000, `start_timeout_ms` 60000,
`close_grace_ms` 2000, `abort_wait_ms` 5000) are in [the Agent Client Protocol](acp.md#settings). A Theater's `runner`
table bounds a Station's connection to its field runner with `connect_timeout_ms` 30000,
`initialize_timeout_ms` 20000 and `request_timeout_ms` 30000
([Theaters](theaters.md)).

## Providers a record can choose

A record that picks a provider (an Agent's `handler`, a Theater's transport or Theater provider, an
Operation's safe house, a pool's `handler`, a secret provider's `provider`) does not make the
provider's name a free text. Every Station reports, at check-in, each provider it has loaded with the
Guatiao kind it serves, the JSON Schema of its configuration and the form over it (the one the
provider declares, else the one its schema implies); Universal Exports reports its own the same way.
A provider added to a library appears there with no change in AI6, and a Station that carries a
catalog larger than `[scheduler] provider_catalog_bytes` (512 KiB) leaves the schemas and forms out
and keeps each provider's digest.

- `GET /v1/user/stations/{id}/providers` answers one Station's providers (`station.read` on the
  Station); `gateway` in place of the Station answers the gateway's own (`config.read` on
  `config:unex`). `GET /v1/user/providers` answers every provider the person may read, once each,
  with the hosts that have it and the IDs whose schema is not the same on every host; `?kind=` limits
  it to one Guatiao kind (`ai6_agent_handler`, `host_exec`, `ai6_safehouse`, ...).
- A field that offers one word (`none`, "No limit") beside another choice carries `x-null-reads-as`
  in the schema: the word where a stored `null` is that word, or `default` where a `null` is the
  same as leaving the key out, so the field shows it unset. `ai6::directorates::m::records`
  writes it by reading each record type with a `null`, the word and no key, and a test over every
  record type says each such field is answered. A form shows "No limit" for a `null` only where
  the schema says so, and saves a `null` it did not change as it was.
- Outer Office draws a field whose schema `format` is `provider:<kind>` as a choice of the providers
  reported for that kind (open to typing only while no host reports any). The field beside it whose
  format is `settings-of:<field>` is drawn from the chosen provider's own schema and form, and
  changes with the choice; `flat-settings-of:<field>` is the same for settings written beside the
  provider's name, as a secret provider's are. A `#section` after the name (`settings-of:handler#agent`)
  limits the form to the provider's fields marked with that `x-section`: an Agent sets only what a
  handler marks `agent`. What the form does not draw stays as stored.
- A write through the gateway (a record route or `apply`) is refused, naming the provider and the
  key, when its settings are not the chosen provider's, and when the provider is not one any host
  reports of that kind while other hosts report providers of that kind. A provider no Station reports
  is not judged: the Stations may be down.

## Configuration providers

A provider holds records of each **family**, each record either **global** or one
**Station's** own. A Station reads its own records over the global ones, key by key; a
family with one record (a singleton, keyed `settings`) takes the Station's whole when it has
one. The provider hands out only configuration that passed every check: an invalid one is
refused, and a running Station keeps the last good one.

### Families

Every family is a record of the configuration provider (the shared database in a deployment);
the "File" column is the name its records take in a family file, and so what a document named for it holds. "Edited in"
says where a person changes it: `ai6ctl` (above) and the gateway's `/v1/user/roster/{kind}`
routes (with `/schema` for the form), with Outer Office's Roster page for the ones it shows. The
`plugin`, `tls`, `cables` and `unex` families decide whom a Station or the gateway trusts: each has
its own action (`config.manage` on `config:plugin`, `config:tls`, ...), and a record that gives up
more than the stored ones do (a SHA-1 pin, a publisher that alone admits a library, a wider
TLS profile, `cross_operation = "station_grants"`, an inline credential) is held back with its
findings until it is sent again with `confirm`: `ai6ctl` asks, or takes `-y`. A tightening or a
no-op is stored at once.

| Family | Directory provider file | Station's own | Singleton | Applies | Edited in | Holds |
| --- | --- | --- | --- | --- | --- | --- |
| `operation` | `operations` | no | no | live | Roster page, route | `[operation.<id>]`, sleepers included |
| `agent`, `role`, `fragment` | `agents` | no | no | live | Roster page, route | `[agent.<codename>]`, `[role.<id>]`, `[fragment.<name>]` |
| `assistant` | `agents` | no | yes | live | Roster page, route | `[assistant]`, Moneypenny's settings |
| `cover` | `covers` | no | no | live | Roster page, route | `[cover.<name>]` |
| `theater` | `theaters` | yes | no | live | Roster page (Theaters), `ai6ctl`, route `theaters` | `[theater.<id>]` |
| `loadout`, `sandbox`, `mcp`, `overlay`, `secret`, `secret_provider`, `pool` | `loadouts` | yes | no | live | Roster page, `ai6ctl`, routes `loadouts`, `sandboxes`, `mcps`, `overlays`, `secrets`, `secret_providers`, `pools`, each under `config.read` and `config.manage` on `config:<family>` | `[loadout.<agent>]` (its `env` holds non-secret values, shown to anyone who reads it), `[sandbox.<name>]`, `[mcp.<name>]`, `[overlay.<name>]` ([overlays](agents.md#overlays)), `[secret.<name>]` (references, never values; a credential written in a [pool account](agents.md#account-pools) that allows it is moved into one named `pool.<pool>.<account>.<key>.<hex>` when the gateway takes the write), `[pool.<id>]` (`credential_scope` names the scope key that seals such a credential, `global` unless set) |
| `cables` | `cables` | yes | yes | live, in Stations | Roster page, `ai6ctl`, own action and confirmation | the whole record: grants, inbound, channels, limits |
| `plugin` | `plugins` | yes | no | restart | Roster page, `ai6ctl`, own action and confirmation | `[[library]]` entries, keyed by their `file` |
| `station` | `station` | yes | yes | live, but the keys named [below](#what-stays-restart-only) | Outer Office (Roster page, Stations > Settings), `ai6ctl`, route `station` | the whole record: the Station's runtime settings |
| `tls` | `tls` | yes | yes | live, for what a Station connects or accepts after it | Roster page, `ai6ctl`, own action and confirmation | the whole record: the Station TLS policy |
| `access` | `access` | no | yes | live, in Universal Exports | Outer Office Access page | the whole record: `[role.<name>]`, `[[rule]]`, `chief` and `delegable` |
| `operation_access` | `operation_access` | no | no | live, in Universal Exports | Outer Office Access page | `[operation_access.<id>]`: an Operation's own `[role.<name>]` and `[[rule]]` |
| `unex` | `unex` | no | yes | live, in Universal Exports, for the keys [named below](#what-stays-restart-only) | Roster page, `ai6ctl`, own action and confirmation | the whole record: Universal Exports' sign-in, limits and assistant |
| `compartment` | `compartments` | no | no | at each call | Outer Office Compartments page | `[compartment.<id>]`: [need-to-know access across Operations](compartments.md) |
| `review` | `reviews` | no | no | live | Roster page, route | `[review.<name>]`: [review policies](review.md) |
| `charge` | `charges` | no | no | live | Roster page (Charges), route `/v1/user/roster/charges` | `[charge.<scope>]`: [charges](charges.md), keyed `m`, `operation:<codename>` or `station:<id>` |
| `registry` | `registry` | no | yes | live, in Stations and Universal Exports | Roster page (Registry limits), `ai6ctl`, route `registry`, under `config.read` and `config.manage` on `config:registry` | the whole record: [the Registry's limits and the provider's](#limits-the-registry-record) |

A Station polls its provider every `[provider] poll` seconds. A family that applies live
reaches requests, the scheduler and new Runs at once; running Runs keep what they
started with. A changed family that applies at restart is logged and listed at check-in in
`config.needs_restart` by name. A revision that fails its checks is refused once: logged,
audited as `config.refused`, and reported at check-in.

#### What stays restart-only

A change to one of these is stored and audited like any other, then logged and listed at check-in
in `config.needs_restart` until the program restarts. Every other key of every family applies at
the next poll. These cannot, because what they configure is a listener, an identity, a loaded
library or a pool already allocated:

| Where | Keys | Why |
| --- | --- | --- |
| `ai6.cfg` | listener address, Station ID and identity, the provider and Registry location | They locate or name the process before it reads a record, and a bound listener has one address. |
| `plugin` | the whole family | A loaded library is held open and, on Windows, locked, so it cannot be swapped under the Station. |
| `station` | `[providers.<id>]` | Configures a provider library as it is loaded. |
| `station` | `[publisher]` `queue` and `control_queue` | The queue of events waiting for Universal Exports and the channel of Mission controls are allocated when the Station starts. |
| `unex` | the sign-in providers, directory, authorizer and accounts, `proxy_*`, the access cache, `key_ttl`, `provider_config_depth` | Provider libraries are loaded and configured when the gateway starts. |
| `unex` | the `[gateway]` keys `runs`, `clients_per_run`, `scrollback_events`, `frame_bytes`, `input_frames_per_second`, `input_queue`, `fanout`, `buffer_budget_bytes` and `client_slots` | Pools already allocated: the gateway's per-Run buffers, queues and connection slots. |

Applied at the next poll, with a request, turn or poll already running finishing on what it
started with:

- The `station` record's other keys and tables: capacity, watchdog, roles, labels, the scheduler,
  Sources, Theater probes and their pace, the API's refused-body drain, the attach hub's new rooms,
  the HTTP timeouts and pauses of the links to Universal Exports (`[publisher]` apart from the
  two queues, and `[attach]` `call_margin` and `command_wait`), and `[peers]` (`handshake_timeout`
  on the next connection; the pairing switches, lifetimes, `pin_attempts` and `max_connections`
  by restarting the Station's own peer listener loop in place). A long poll in flight ends by the
  timeout it began with; the next one uses the new one.
- `cables`, `theater` and `tls`.
- In Universal Exports: the sign-in policy; Moneypenny (on or off, her Agent, her limits and views,
  `route_text_bytes`); `[controls]`, `[timeline]`, `[search]`, `[attach]` and `[text]`; the
  `[gateway]` keys read per request (`board_runs`, the access-token and session keys,
  `compartment_audit`); `attach_token_ttl` and `write_lease_ttl`, which last that long for the
  tokens and leases issued after the change; and `station_token_min_bytes` and `origin_bytes`.
- The `unex` record's `[login]` table, `login_tries_per_address`, `client_address_header` and
  `trusted_proxies`: the login and resume throttles are rebuilt when any of them changes. The counts
  the Registry holds stand, so nobody held off is let through; what one gateway holds in its own
  memory starts over. `login_tries_per_name`, `[login] address_window`, `name_window` and `forget_every` are
  read and ignored (a notice names them at start).

The gateway's Station token and public origin come from `ai6.cfg` and cannot change while it runs,
so a `station_token_min_bytes` or `origin_bytes` they do not satisfy is refused and logged by Universal Exports,
and the earlier values stay.

Moneypenny is built when the gateway starts even while `assistant` is off, so that a later change
can switch her on: the pages directory (`[unex.pages] dir`) is created at start whether or not she
answers.

The `tls` family applies to a connection made after the change: the policy a Station reports and
warns of at check-in changes at the next poll, and a TLS client or the `ai6 peer` command reads
the record each time it connects or runs. A connection already open keeps the policy it was
made under.

The `cables` record applies to the Station's relay at the next poll: grants, inbound choices,
channels, fan-out, rates, body size, lifetimes and `cross_operation` take effect for the sends and
deliveries that follow, and a Cable already stored keeps what it was sent with. Universal Exports
builds the relay it uses for a Liaison call from the record as it is when the call arrives.

A changed `theater` record builds the transport of each new or changed Theater and forgets a
removed one at the next poll; a Run already on a Theater keeps the transport it started with, and
a Theater a Mission's ephemeral template made is left alone.

The `station` record's own keys; seconds may be fractional. Its tables bound and pace the
Station's work ([Station runtime limits](#station-runtime-limits)), and its `[providers.<id>]`
tables configure providers.

<!-- schema:record.station:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `max_concurrent_missions` | 4 | **Runs at once.** Agent Runs it runs at once. |
| `stall_timeout` | 300 | **Stall a silent Run after.** Seconds without new output (response text, tool calls or terminal lines) before a Run stalls; an open connection that sends nothing is silence. |
| `loop_timeout` | 300 | **Stall a repeating Run after.** Seconds without novel terminal output before repeated output stalls a Run. |
| `loop_min_lines` | 50 | **Repeated lines before a loop counts.** Repeated terminal lines required before loop detection applies. |
| `blocked_after` | 10 | **Mark a Run blocked after.** Quiet seconds before a prompt-shaped terminal tail marks a Run blocked. |
| `max_runtime` | none | **Longest a Run runs.** Longest a Run runs, in seconds. |
| `history` | 4,096 | **Lines remembered for loop detection.** Distinct terminal lines kept for repeated-output detection. |
| `normalize_digits` | `false` | **Ignore digits when comparing lines.** Whether digit runs are normalized when comparing terminal lines for loops. |
| `roles` | both | **What this Station does.** `control` (elects Headquarters) and `execution` (runs assigned Missions). |
| `labels` | none | Placement labels. |
| `terminal` | see meaning | **Terminal provider.** The terminal provider harnesses run in. Default: one that suits the handler. |
| `assistant_tools_url` | see meaning | **Moneypenny's tools address.** The address Moneypenny's harness reaches her tools at, as a base URL; her tool path is joined to it. Default: the Universal Exports address this Station publishes to. |
| `resources_every` | 60 | **Sample a Theater's resources every.** Seconds between samples of each remote Theater's resources; 0 leaves only the requirements probe. |
| `load_sample_every` | 5 | **Sample this host's load every.** Seconds between samples of this host's load on a Windows Station, which has no load average of its own and estimates one from the processor queue and the busy CPUs; 0 leaves the load unknown. Other hosts ignore it. |
| `safe_house_caches` | see meaning | **Rebuildable cache directories.** Directory names the Station's charge may remove from a finished Mission's safe house. Default: `target`, `node_modules` and `.dart_tool`. |
| `safe_house_cache_age` | 604,800 (7 days) | **Leave a finished safe house alone for.** Seconds a finished Mission's safe house is left alone before its caches may go. |
| `partial_line_bytes` | 4 KiB | **Longest partial terminal line.** Bytes of a terminal line the watchdog holds before it counts as a line. |
| `providers` | none | **Provider configurations.** `[providers.<id>]`: provider `<id>`'s Guatiao configuration when the Station builds it with none of its own (handlers, terminals and safe houses). |
<!-- schema:record.station:end -->

The `tls` record is a coqui-peer-tls policy document, read over the library's default (the
intermediate preset): a key it names replaces the default's, and an unknown key is refused. A preset is
written out as its values, `tls_versions = ["1.3"]` for modern; the keys are `tls_versions`,
`cipher_suites`, `kx_groups`, `cipher_profiles`, `crypto`, `pin_digests`, `check_validity`,
`allow_chain_when_pinned`, `allow_resumption`, `require_ems`, `acl` and the table `[waiting]`
(`per_source`, `total` and `rerecord`, a duration: `60`, `30s` or `250ms`, never `[secs, nanos]`).
The shipped `default` [policy](#policies-the-policies-record) expects each key at the library's default (its `tls`
section): a setting that differs is a finding, logged and sent at check-in in the Station's `settings`, naming the key,
its value and what the policy accepts.

The `unex` record's own keys, and its tables `[gateway]`, `[controls]`, `[timeline]`, `[login]`
and `[text]` ([Universal Exports limits](#universal-exports-limits)). A credential written inline
in a provider's configuration is reported: name a file there instead.

<!-- schema:record.unex:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `authenticators` | none | **Sign-in providers.** The Authenticator providers for sign-in, in the order they are asked. Each answers only for the credentials it claims: a key provider for a bearer key, the others for a name and a password. Default: none; nobody signs in. |
| `directory` | none | **Directory provider.** The Directory provider ID; required when user access is configured. |
| `directory_config` | none | **Directory provider's configuration.** The Directory's configuration. |
| `authorizer` | none | **Custom authorizer.** A custom Authorizer provider ID, in place of the `access` record's role policy; the gateway's chief tier still applies beside it. |
| `authorizer_config` | none | **Custom authorizer's configuration.** The custom Authorizer's configuration. |
| `accounts` | see meaning | **Accounts provider.** The Accounts provider ID that keeps the accounts people sign in with, for the account routes. Default: the Authenticator when it offers accounts too. |
| `accounts_config` | none | **Accounts provider's configuration.** The Accounts provider's configuration. |
| `proxy_user_header` | none | **Reverse proxy's user header.** The sanitized header a trusted reverse proxy sets to the signed-in user. |
| `proxy_lookup_by` | `name` | **Directory attribute of the proxy's user.** The Directory attribute that resolves the reverse proxy's user. |
| `page_authenticator` | none | **Page viewers' authenticator.** The Authenticator provider ID that names the person asking for one of Moneypenny's pages from the request itself: `coqui_access_mtls` on the gateway's own TLS, `coqui_access_proxy` behind a front door. It answers only under the pages' base, never for `/v1`. Pages know a person by the page cookie alone. |
| `page_authenticator_config` | none | **Page viewers' authenticator's configuration.** The page authenticator's configuration. |
| `secret_fields` | none | **Credential fields of the provider configurations.** Names of fields in the provider configurations above (and in `authenticators` and `sign_in_policy`) that hold a credential, besides those a provider's own schema marks sensitive. Such a field takes a secret reference (`{ provider = "file", key = "..." }` or `{ secret = "name" }`) read when the provider is built; a literal still works, is listed by name (never its value), and is shown as `<redacted>` wherever the record is shown. Default: none; no name is assumed. |
| `login_tries_per_address` | 10 | **Failed tries per client address.** Failed password or key tries one client address may make in `[login] window`. |
| `login_tries_per_name` | none | **Tries per account name (no longer used).** No longer used: read, ignored and named in a notice at start. A name's tries from everywhere are `[login] per_account_all`. |
| `client_address_header` | none | **Reverse proxy's client address header.** The header a trusted proxy sets to the client address. |
| `trusted_proxies` | none | **Proxies trusted to set the client address header.** Addresses and networks (`192.0.2.7`, `10.0.0.0/8`, `2001:db8::/32`) whose connections are believed when they carry `client_address_header`; from any other connection the header is ignored and the address is the connection's own. `any` and a network of every address are refused. Default: none, which with a header set means loopback. |
| `access_cache_ttl` | 5 | **Keep a found person or a grant for.** Seconds a found person or a granted action is kept; 0 keeps none. |
| `access_cache_negative_ttl` | 1 | **Keep a miss or a denial for.** Seconds "no such person" or a denial is kept; 0 keeps none. |
| `access_cache_entries` | 10,000 | **Lookups and decisions kept.** The most lookups, and decisions, kept; 0 keeps none. |
| `key_ttl` | 7776000 (90 days) | **Personal API key lifetime.** Seconds a personal API key lives when its maker names no expiry; 0 makes such keys last until revoked. |
| `assistant` | `true` | **Serve Moneypenny.** Whether Moneypenny is served. |
| `assistant_agent` | `moneypenny` | **The Agent that is Moneypenny.** The roster Agent that is Moneypenny. |
| `route_text_bytes` | 128 | **Longest route text filter.** The longest `text` filter an Outer Office route may carry, in bytes: in Moneypenny's links and cards, and in the page a message was sent from. 0 reads as 1. |
| `provider_config_depth` | 64 | **Deepest provider configuration.** How deeply nested a provider configuration may be. |
<!-- schema:record.unex:end -->

`[sign_in_policy]`, which methods a sign-in may use and from where ([the sign-in policy](access.md#the-sign-in-policy)).
Unlike the tables below it applies as soon as the record changes, and a route edits it:

<!-- schema:record.unex.sign_in_policy:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `provider` | `coqui_signin_rules` | **Provider.** The sign-in policy provider ID, from those the gateway reports. Default: `coqui_signin_rules`, ordered rules. |
| `config` | none | **Provider's configuration.** The provider's configuration, checked against the provider's own schema. |
<!-- schema:record.unex.sign_in_policy:end -->

#### Single sign-on

`[negotiate]`: signing in with a Kerberos ticket at `POST /v1/auth/negotiate`
([Single sign-on](access.md#single-sign-on-kerberos)). It has an effect once `authenticators` lists a provider that
takes tickets. All of it applies as soon as the record changes but which file `binding_certificate` names, which is
taken when the gateway starts; the file itself is read again when it changes.

<!-- schema:record.unex.negotiate:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `binding_certificate` | see meaning | **Certificate clients see.** The PEM file of the certificate clients see, its own certificate first: the proxy's where a proxy ends TLS. A client binds its ticket to that certificate, so a ticket relayed from another server is refused. The file is read again when it changes, so a renewed certificate needs no restart; naming another file does. Default: none, and then the provider's `channel_binding` must be `off`, or this way in is left out. |
| `max_ttl` | none | **Longest first token.** Longest time the first token of such a sign-in lasts, however long the ticket or the gateway would let it; `none` leaves those two alone. |
| `context_seconds` | 30 | **A second round trip waits.** Seconds the cookie of a sign-in that takes a second round trip lasts, more than 0. |
| `header_bytes` | 90,000 | **Longest ticket header.** Longest `Authorization` header read, in bytes, at least 1. A ticket that lists many groups is long; a proxy in front has a limit of its own. |
| `plain` | `false` | **Accept requests without HTTPS.** Whether a request that did not come over HTTPS may sign in this way. |
<!-- schema:record.unex.negotiate:end -->

### Universal Exports limits

Outer Office browser links use the HTTPS front door's existing WebSocket
upgrade by default. To offer WebTransport, set `webtransport = true` under
`[unex]`, provide a browser-trusted certificate and key under `[unex.tls]`,
and forward UDP from the public HTTPS origin to the WebTransport listener.
`webtransport_listen` can override the UDP bind address. The gateway reports
the opt-in at startup. A browser falls back to the link over WebSocket when the
WebTransport path is unavailable.

**Risk of `webtransport = true`.** QUIC's default flow-control windows let a WebTransport
session that has not yet proven its key buffer about 250 MB before the gateway's own limits
apply, and the transport library does not yet bound its streams or expose QUIC's transport
limits. The `browser_unproven_*` limits count links, not the bytes each holds, so they do not
cover this. Leave WebTransport off on a gateway that strangers can reach until
coqui-transport-web bounds its streams.

A browser link must prove its key and name its sign-in within `browser_proof_wait` seconds of
its first byte, one deadline for the whole of it. Links that have not yet done so draw on their
own budget (`browser_unproven_links`, and `browser_unproven_per_address` for one client
address), so they never take a place from a proven link (`browser_links`,
`browser_links_per_sign_in`). Raising any of these is reported. The link's
message size is the largest any protocol on it needs; each protocol's own smaller limit is
enforced on its stream, and a message over it ends that stream alone. A sign-in that already
holds `browser_keys_per_sign_in` keys drops its oldest when it pairs another, and the drop is
audited (`browser_link.evict`, as is each new key, `browser_link.pair`, resource
`sign-in:ID`). When a browser's link is refused or fails for any reason, the app uses the plain
Run and chat routes.

Replicas behind a single origin share the Registry, so that pairing and Station enrolments survive
reconnects, and each holds the same key as `browser_link_identity`; so it holds the same `pages_key` and
`agent_link_identity`. A gateway that finds another host's gateway has recorded a different link key
reports a `gateway-link-key` degradation.

#### The gateway's keys

The gateway's `browser_link_identity`, `agent_link_identity`, `[unex.liaison] identity` and `pages_key` are
references to secrets, written as `station_token` and `proxy_secret` are: `{ provider = "NAME", key = "KEY" }`
with the provider's own fields beside them. A link key is the PEM text of a PKCS#8 key, which is how the file
provider already holds the files earlier releases made; `pages_key` is 32 bytes written as base64 text. Any
provider that can read a secret holds one: `file`, `env`, `system` (the Windows Credential Manager or the Linux
Secret Service), `bitwarden` and the providers a library gives the gateway (`[unex.plugins]`). Replicas behind
one origin name the same secret.

The gateway reads each key at start and stops, naming the setting, when it does not find one, whether
`ai6.cfg` names it or not. It never makes a key at start: a gateway that came up with a new key would be a
different gateway to every relay and Station that pinned the old one, and two gateways given a mistyped
reference would each make their own. `universal-exports config make-keys` makes each key that `ai6.cfg` names
and its provider does not hold yet, stores it there and prints `made <setting> in ...` (`held ...` for one
already there); run it once, on one gateway, before the first start. Only a provider that can store takes a
made key, and for another the key is stored by hand.

**An existing deployment moves with no change** while the files earlier releases made are at their places: a key
that `ai6.cfg` does not name is the file at `moneypenny/agent-link-identity`, `browser-link-identity` and
`liaison/identity` in the state directory, and `.key` in the pages directory, and is used as it is. To move a key
into a secret provider, store the file's contents there (for `pages_key`, `base64 -w0 .key`, which is the
32 bytes as text), set the key in `ai6.cfg` to that secret, check it with `universal-exports config check` and
restart; only then remove the file. `config check` prints a line for each key (`key <setting>: not named; the
secret file ... is used as it is`, with what to store and which setting to set, or `named, held by ...`) and
an `error` line for a key that is neither named nor present, so a deployment runs it before it restarts the
gateway. A new deployment names where each key is kept and runs `universal-exports config make-keys` once.

Gateways that share a Registry also share `[unex] relay_key`, the file they seal what they mail each other
with (a person's bearer never enters the Registry in the clear). The first gateway to start makes it, readable by its
user alone (default `relay-key` in the state directory); copy it to every replica before they start, or each seals
what the others cannot open. A gateway whose key differs from the others' is found by a check document in the
Registry, reports a `gateway-relay-key` degradation, keeps running and relays nothing.

The `unex` record's tables bound and pace the gateway; those [named above](#what-stays-restart-only) apply at restart, the rest at the next poll. They follow the
[Limits](#limits-the-registry-record) rules: a count or size is a whole number and `null` or `"none"` takes the
bound away, seconds may be fractional, a value past its default is reported at start,
and only a zero where nothing could pass is refused.

```toml
[gateway]
runs = 32                         # live Runs, instead of 16
frame_bytes = "none"                  # no bound on a frame (reported)

[controls]
pending_per_station = 8
```

`[gateway]`

<!-- schema:record.unex.gateway:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `runs` | 16 | Live Runs. |
| `board_runs` | 2,000 | **Runs on the Mission board.** Runs the Mission board lists from the Registry's records, the most recently updated ones; a Run still live is always listed. |
| `clients_per_run` | 12 | **Browser connections per Run.** Simultaneous browser connections to one Run. |
| `scrollback_events` | 64 | **Frames kept for a late client.** Value frames kept per Run for a client that joins late. |
| `frame_bytes` | 256 KiB | **Largest frame.** Bytes of one WebSocket or ingress frame. A Station is told at registration how much terminal output that leaves room for, and splits longer output to fit. |
| `input_frames_per_second` | 40 | **Browser input frames a second.** Browser input frames accepted per connection per second. |
| `input_queue` | 64 | **Queue to the Stations.** Input waiting at once for each Station (and for the Runs no Station holds), at least 1; `[unex.relay] mail_per_addressee` bounds it as well. |
| `fanout` | 8 | **Queue per Run viewer.** Capacity of each per-Run viewer queue, at least 1. |
| `buffer_budget_bytes` | 512 MiB | **All the gateway's buffers.** Bytes the gateway may hold in buffers across every Run and connection; the configuration is refused when its limits could exceed it. |
| `client_slots` | 100,000 | **Browser connection slots.** Browser connections the gateway keeps slots for; the configuration is refused when its Runs times connections per Run could exceed it. |
| `attach_token_ttl` | 300 | **An attach token lasts.** Seconds an attach token lives, more than 0. |
| `write_lease_ttl` | 30 | **A terminal write lease lasts.** Seconds a terminal write lease lives, more than 0. |
| `station_token_min_bytes` | 32 | **Shortest Station token.** Characters the Station token holds at least; a smaller value accepts a shorter token. |
| `origin_bytes` | 2 KiB | **Longest public origin.** Bytes of the public origin. |
| `access_token_ttl` | 3,600 | **A sign-in lasts.** Seconds a sign-in that names no lifetime gets, and each of its renewals gives from then, more than 0 and within `access_token_max_ttl`. Longer: a stolen token works that long. |
| `access_token_max_ttl` | 86,400 (a day) | **Longest token a request may ask for.** The longest lifetime a request for a token may name, in seconds; a renewal gives that lifetime again, within this. |
| `session_idle` | 1,800 | **Idle sign-in ends after.** Seconds a sign-in may go without a renewal before it ends; each renewal, which an open app makes while its person works, moves the deadline on. A token lasts the shorter of this and `access_token_ttl`. `"none"` turns the idle limit off. |
| `session_max` | none | **Longest renewed sign-in.** How long renewing keeps a sign-in going, in seconds from when it was made; the password is not asked again until then. `0` turns renewal off, `"none"` (the default) lets it run on while the person keeps working. |
| `session_cookie` | `true` | **Keep a browser's sign-in in a cookie.** Whether a browser's sign-in also gets an HttpOnly cookie, so a reload signs it back in up to `session_max` after signing in; with `false`, or `session_max` at `0`, a sign-in lives in the app's memory alone. |
| `compartment_audit` | 60 | **Between audit records of a compartment read.** Seconds between audit records of one person's reads of one resource allowed only by one compartment; the app polls, so `0` writes one for every read. |
| `ready_answer_life` | 5 | **The readiness answer is kept.** Seconds `GET /ready` keeps its answer, so a probe asks the Registry no more often than that; `0` asks for every probe. |
| `socket_buffer_bytes` | 256 KiB | **Smallest socket write buffer.** Bytes the write buffer of a browser's socket holds at least, whatever `frame_bytes` (it holds twice that when that is more). |
| `browser_keys_per_sign_in` | 16 | **Browser keys per sign-in.** Browser Noise keys one sign-in may pair. |
| `browser_links` | 64 | **Proven browser links at once.** Browser links served at once that have proven a paired key. |
| `browser_unproven_links` | 8 | **Unproven browser links at once.** Browser links held at once that have not yet proven a paired key. They never take a place from a proven link, so strangers cannot starve a signed-in browser. |
| `browser_unproven_per_address` | 2 | **Unproven browser links per address.** Unproven browser links one client address may hold at once. Behind a front proxy the address is the one `client_address_header` names. |
| `browser_links_per_sign_in` | 4 | **Browser links per sign-in.** Proven browser links one sign-in may hold at once. |
| `browser_proof_wait` | 10 | **A browser link must prove itself within.** Seconds a browser link has, from its first byte, to prove its key and name its sign-in before it is dropped; one deadline for the whole of it. Longer: an unproven link is held that long. |
| `browser_streams` | 8 | **Streams per browser link.** Streams one browser link can open at once. |
| `station_links` | 64 | **Proven Station links at once.** Station links served at once that have proved the key their Station enrolled. A Station holds one: a new link of the same Station takes the place of its old one. |
| `station_unproven_links` | 8 | **Unproven Station links at once.** Station links held at once that have not yet proved a key. They never take a place from a proven link. |
| `station_proof_wait` | 10 | **A Station link must prove itself within.** Seconds a Station link has, from its first byte, to prove its key and name its Station before it is dropped; one deadline for the whole of it. |
| `station_recheck` | 1 | **Check a Station link every.** Seconds between the gateway's checks that a Station's link may still be served: that its key is still the one enrolled and that no newer link of the Station has taken its place. A link that fails the check ends within this time. |
| `station_link_staleness` | 3 | **A Station link needs a Registry read within.** Seconds the gateway's copy of the Station enrolments may go without a successful read of the Registry before every Station link it serves ends: a link is served only on what the Registry said lately. At least `station_recheck`. Longer: an older answer is served on. |
| `station_link_heartbeat` | 15 | **Heartbeat on a Station link.** Seconds between the gateway's heartbeats on a Station link; a link that answers none within `station_link_heartbeat_misses` of them is taken as lost and ends. |
| `station_link_heartbeat_misses` | 3 | **Heartbeats a Station link may miss.** Heartbeats a Station link may miss before it is taken as lost. |
| `node_links` | 64 | **Links of Stations' nodes at once.** Links of Stations' nodes held at once (`[node] dial = ["gateway"]`), through which a Station's host is reached. A node holds one: a new link of the same Station's node takes the place of its old one. They are checked and kept by the `station_*` settings above. |
| `node_joins` | 32 | **Streams to nodes at once.** Streams to Stations' nodes this gateway carries at once, each joined to one a Station or a person opened; one past it is refused. |
| `node_joins_per_opener` | 8 | **Streams to nodes for each asker.** Streams to Stations' nodes one Station, or one person, may hold at once. A link carries at most 16 of them whatever this says. |
| `host_recheck` | 10 | **Check who may reach a Station's host every.** Seconds between the gateway's checks, for each person who enrolled a Bohío client key and holds a grant to a Station's node, that the person still holds `station.host` on that Station. A person's key is accepted by a node only while the latest check says yes. |
| `host_answer_life` | 60 | **A check of who may reach a Station's host stands for.** Seconds a check that a person holds `station.host` stands once the gateway made it; a node refuses the person's keys when the newest answer is older. At least `host_recheck`. |
| `bohio_key_proof_wait` | 600 | **A Bohío client key must prove itself within.** Seconds a Bohío client key a person enrolled waits for a node to see it complete a handshake, which proves its holder has the private key; an enrolment not proved by then lapses. |
| `host_keys_per_person` | 8 | **Bohío client keys one person may hold.** Bohío client keys one person may hold at once, pending and proved; one past it is refused. |
| `host_act_wait` | 180 | **A repair of a Station's host may take.** Seconds a person's request that a Station's host run a repair waits for the Headquarters Station's answer; an install and its health wait are part of it. |
| `host_acts_waiting` | 16 | **Repairs of Station hosts waiting at once.** Requests for a Station's host that wait for an answer at once through one gateway; a request past it is refused with a wait. |
| `theater_grant` | `info`, `fs.read`, `fs.write`, `exec`, `shell` | **Permissions of a Station on a Theater's host.** The Bohío permissions the gateway grants, on the node of another Station's host, to each Station that manages a Theater whose `access` names that host (`access = { station = "<id>" }`), written when the Theater is stored and taken away when it is removed or changes. An exec or a shell is judged by the policy in force as a grant a person makes is. |
| `theater_grant_roots` | `/` | **Directories of a Station on a Theater's host.** The directories the file operations of those grants reach. |
| `attach_tries` | 60 | **Attach tries from one address.** Attach tokens, connection tickets and socket opens one client address may try in a minute (an IPv6 address counts as its /64 network), at least 1. A try past it is refused with a wait, whatever it names. |
| `mcp_requests_per_minute` | see meaning | **Outside assistant requests a minute per person.** Requests to `/v1/mcp` per person in one minute across all credentials and gateways. Default: the `assistant.external.tool_calls_per_minute` setting (120). |
| `usage_wait` | 20 | **A usage read waits.** Seconds a request to read an account's usage waits for a Station's answer, more than 0; past it the person is told the read is still asked for, and the answer shows later. |
| `link_key_kept` | 2,592,000 (30 days) | **Another gateway's link key counts for.** Seconds the link key another host's gateway recorded still counts, more than 0. Past it that host is taken as retired, and a different key there is no longer reported. Read when a gateway starts. |
<!-- schema:record.unex.gateway:end -->

`[controls]`

<!-- schema:record.unex.controls:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `controls` | 1,024 | **Controls held.** Controls held for status reads and replays; past it the oldest closed one goes, or the control is refused. |
| `pending_per_station` | 64 | **Open controls per Station.** Controls one Station may have open. |
| `ttl` | 120 | **An open control waits.** Seconds an open control waits for its Station before it expires. |
| `poll_wait` | 1 | **A Station's poll waits.** Seconds a Station's poll waits for a control when it names no wait. |
| `max_poll_wait` | 25 | **Longest poll a Station may ask for.** The longest wait a Station's poll may ask for, in seconds. |
| `idempotency_key_bytes` | 128 | **Longest idempotency key.** Bytes of an idempotency key. |
| `reason_chars` | 512 | **Longest operator reason.** Characters of an operator's reason; longer text is cut. |
<!-- schema:record.unex.controls:end -->

`[timeline]`

<!-- schema:record.unex.timeline:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `page` | 50 | **Items in a page.** Items in a page when the request names no limit, at least 1. |
| `max_page` | 200 | **Most items a page may ask for.** The most items a page may ask for. |
| `text_chars` | 256 | **Longest item text.** Characters of one item's text; longer text is cut. |
| `audit_page` | 100 | **Audit records in a page.** Records in a page of the audit log when the request names no limit, at least 1. |
| `max_audit_page` | 500 | **Most audit records a page may ask for.** The most records a page of the audit log may ask for. |
| `audit_scan` | 10,000 | **Audit records read for a page.** Audit records one request reads to fill a page: past it the answer stops and gives the cursor to go on from. |
| `attention_items` | 100 | **Attention items listed.** Items the attention summary lists; past it the oldest go, and the summary says so. |
| `attention_history` | 604,800 (7 days) | **Past conditions the attention summary shows.** How far back, in seconds, the attention summary looks for a condition that has since passed, such as a refused configuration a later revision replaced. `"none"` looks as far as the audit log goes. |
| `attention_reads` | 500 | **Mission briefs read for a brief.** Missions whose briefs one brief or tasks read looks at, the ones that changed last first; the rest are counted and the answer says it is incomplete. |
<!-- schema:record.unex.timeline:end -->

`[search]`: searching Missions ([Missions](missions.md#searching-missions)).

<!-- schema:record.unex.search:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `page` | 25 | **Missions in a page.** Missions in a page when the request names no limit, at least 1. |
| `max_page` | 200 | **Most Missions a page may ask for.** The most Missions a page may ask for. |
| `scan` | 20,000 | **Briefs one search reads.** The most briefs one search reads from the Registry; a Mission beyond them is not found. |
| `filter_bytes` | 256 | **Longest search filter.** The most bytes any one search filter may carry. |
<!-- schema:record.unex.search:end -->

`[attach]`: people attached to a Run through the gateway.

<!-- schema:record.unex.attach:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `clients` | 16 | **People attached to a Run.** People attached to one Run at once, per gateway. |
| `queue` | 256 | **Requests waiting for a Station.** Requests of attached people waiting for their Station to take them, for each Station. With a shared Registry, `[unex.relay] mail_per_addressee` also bounds the Station's mail, and commands expire unread after `[unex.relay] mail_ttl`. |
| `backlog` | 1,024 | **Frames queued for one person.** Frames queued for one attached person's socket; one who falls further behind is let go and may attach again. |
| `prompt_bytes` | 16 KiB | **Longest prompt.** Bytes of one prompt. |
| `frame_slack` | 4 KiB | **Slack of a frame.** Bytes a frame may hold beyond the largest prompt written out in JSON (six bytes for each byte of the prompt, at worst): what a hello, an answer or any other frame needs. |
| `socket_bytes` | 1 MiB | **Largest frame the socket takes.** Bytes the socket takes of one frame before it is closed. A frame past what a prompt within `prompt_bytes` takes, and within this, is answered with an error and the socket stays open. |
| `hello_timeout` | 10 | **Longest wait for a hello.** Seconds a socket may take to say who it is. |
| `max_wait` | 25 | **Longest poll a Station may ask for.** The longest wait a Station's poll for requests may ask for, in seconds. |
| `poll_wait` | 1 | **A Station's poll waits.** Seconds a Station's poll waits when it names no wait. |
| `recheck_every` | 30 | **Sign-in and role checked every.** Seconds between looks at whether an attached person's sign-in and right to converse stand; one who no longer holds them stops receiving. |
| `detach_wait` | 30 | **Detach waits for the Station.** Seconds a detach waits for the Station to answer the prompts the person made just before it, so a prompt followed at once by a detach is not lost; one still unanswered when it ends is told as an error. `none` waits until the Station answers. |
<!-- schema:record.unex.attach:end -->

`[login]` (the tries allowed are the flat `login_tries_per_address` and `login_tries_per_name`)

<!-- schema:record.unex.login:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `name_bytes` | 64 | **Longest account name counted.** Bytes of an account name the tries are counted under; longer names are cut. |
| `forget_every` | 256 | **Tries between sweeps of old counters (no longer used).** No longer used: waiting sign-ins and counts of tries are swept by the clock. Read and named in a notice when it is not 256. |
| `address_window` | 60 | **One address's tries are counted over (no longer used).** No longer counts anything: every try is counted over `window`. Read and named in a notice when it is not 60 seconds. |
| `name_window` | 600 | **One account name's tries are counted over (no longer used).** No longer counts anything: every try is counted over `window`. Read and named in a notice when it is not 600 seconds. |
| `pending_seconds` | 300 | **A sign-in waits for its next step.** Seconds a sign-in that has passed its first step waits for the next one. |
| `pending_tries` | 5 | **Tries at a waiting sign-in's next step.** Tries at the next step one waiting sign-in allows before it ends; every try is also counted against the account. |
| `enrol_fresh_seconds` | 300 | **A sign-in may replace a second factor for.** Seconds a sign-in stays fresh enough to replace its person's second factor without a code from the one they have. |
| `max_pins` | 4 | **Pins one account may hold.** The most certificate pins, and the most certificate-field entries, one account may hold. |
| `window` | 900 | **A failed try counts for.** Seconds a failed try counts. Every limit below is over this window. |
| `per_account` | 5 | **Failures one address may make at one account.** The failures one address may make at one account in a window. |
| `per_network` | 50 | **Failures one IPv6 /48 network may make.** The failures one IPv6 /48 network may make at any account in a window. One /48 holds 65,536 /64s, each counted as an address. |
| `per_account_all` | 100 | **Failures at one account from everywhere.** The failures at one account from everywhere in a window, devices that have signed in as it apart. Keep it well above what a person makes by mistake: past it the person on a new device waits until the window passes or an administrator unlocks the account. |
| `per_device` | 5 | **Failures one known device may make.** The failures one device that has signed in as an account may make at it in a window. The limits above do not touch such a device. |
| `per_unknown` | 100 | **Failures all visitors of unknown address may make.** The failures every visitor whose address is not known may make together in a window. |
| `slow_after` | 4 | **Failures after which tries slow down.** The failures at an account, from anywhere, after which each further try waits longer. |
| `slow` | 2 | **Seconds each slowed try waits longer.** Seconds each such try waits longer than the one before. |
| `slow_most` | 30 | **Longest a slowed try waits.** The longest a slowed try waits, in seconds. |
| `refusal` | 2 | **Least time a refusal takes.** The least time a refusal takes to be answered, in seconds, so that a refusal and a wrong secret take alike. |
| `per_person` | 5 | **Failures at a person's later steps in a window.** The failures of the steps after the first that one person may make in a window. |
| `per_person_day` | 20 | **Failures at a person's later steps in a day.** The failures of the steps after the first that one person may make in a day. |
| `day` | 86,400 (a day) | **How long the day of the daily limit is.** Seconds the day of `per_person_day` lasts. |
| `held_most` | 64 | **Slowed tries that may wait at once.** The tries that may wait at once in one gateway, each holding a connection; one past it is refused and not counted. |
| `checks_most` | 8 | **Password checks at once.** The password checks one gateway process runs at once: a sign-in, a password step, a second-factor code and the making of a new password hash each take one place while they hash. Each check takes the memory its hash names (19 MiB for the default Argon2id), so this times that memory is what the checks may hold together, on top of what the gateway uses at rest; a hash that names more memory takes the same one place. A check past it waits `checks_wait`, then is refused as busy and is not counted as a failed try. |
| `checks_wait` | 2 | **Seconds a password check waits for a place.** Seconds a password check waits for a place among `checks_most` before it is refused as busy (503, try again). |
| `checks_kept` | 2 | **Password check places kept for known people.** The places of `checks_most` kept for people the gateway already knows: a browser that holds a device mark of the account, a sign-in at its second step, and an administrator making a password. Tries of anybody else never take them, so a flood of strangers' tries does not keep these out. 0 keeps none; it is less than `checks_most`. |
| `records_most` | 10,000 | **Records of tries kept.** The records of addresses, networks and accounts kept at most; the oldest goes first, and never one that is refusing somebody. |
| `device_days` | 30 | **Days a browser is known as a device.** Days a browser that has signed in is known as that account's device; 0 marks no device. |
<!-- schema:record.unex.login:end -->

`[text]`

<!-- schema:record.unex.text:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `agent_reason_chars` | 512 | **Longest reason for lowering a clearance.** Characters of the reason that lowers an Agent's clearance. |
| `green_ink_max_grant` | 31,536,000 (365 days) | **Longest green ink grant or clearance.** The longest a green ink grant or a clearance may last, in seconds. |
| `green_ink_note_bytes` | 1,024 | **Longest green ink note.** Bytes of a green ink note, counted as the Registry counts it. |
| `green_ink_expired_window` | 2,592,000 (30 days) | **Expired green ink listed by default.** How far back the list of expired green ink requests reaches when it is not told. |
| `held_reason_chars` | 1,024 | **Longest reason for a held brief's decision.** Characters of the reason for a held brief's decision. |
| `roster_target_bytes` | 512 | **Longest roster target line.** Bytes of a roster record's target line; longer text is cut. |
| `attention_cause_bytes` | 160 | **Longest cause of an unread attention source.** Bytes of the cause the attention summary names for a source it could not read; longer text is cut. |
| `roster_key_bytes` | 128 | **Longest roster key.** Bytes of a roster record's key. |
| `roster_history` | 10 | **Definitions kept of a roster record.** How many definitions of a roster record the store keeps for `ai6ctl history` and `restore`: the last ones, each with its revision, time and person; `0` keeps none. |
| `access_name_bytes` | 128 | **Longest role, Operation or account name.** Bytes of a role name, an Operation ID or an account name in the access and account routes. |
| `mission_title_chars` | 512 | **Longest Mission title.** Characters of the title of a Mission a person starts. |
| `mission_prompt_bytes` | 64 KiB | **Longest Mission instructions.** Bytes of the instructions of a Mission a person starts. |
| `document_bytes` | 1 MiB | **Longest document.** Bytes of one document's Markdown (a brief, a green ink request, a held brief, a review, a charge's report or a Report); the author's body is cut to fit after the frontmatter. |
| `document_references` | 256 | **References resolved in a document.** References resolved in one document; those past it stay plain text. |
| `document_board_wait` | 5 | **A document waits for boards.** Seconds a document waits for the Headquarters Station to name the boards of the Sources a Mission or Operation reference leads to; past it the reference carries none. |
| `review_reason_bytes` | 2 KiB | **Longest reason over a review.** Bytes of the reason a person gives when they decide over a review; a longer one is refused. |
| `host_grant_bytes` | 256 | **Longest text of a host grant.** Bytes of each text of a grant to a Station's host: its ID, a directory, a program, a forward rule, and the label of a person's key. A longer one is refused. |
<!-- schema:record.unex.text:end -->

`[pairing]`

<!-- schema:record.unex.pairing:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `pending_per_station` | 8 | **Pairing requests per Station.** Operator pairing requests waiting for one Station at once. |
| `pending_per_person` | 4 | **Pairing requests per person.** Operator pairing requests one person may have waiting at once. |
| `wait` | 30 | **A pairing request waits.** Seconds an operator pairing request waits for its Station to answer. |
<!-- schema:record.unex.pairing:end -->

`[liaison]`, the waits and pages of [Liaison](liaison.md)'s links (the links themselves are
`[unex.liaison]` of the gateway's own file):

<!-- schema:record.unex.liaison:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `dial_wait` | 10 | **A dial waits.** Seconds a dial to another gateway has to connect. |
| `proof_wait` | 10 | **A proof waits.** Seconds the other end of a link has to prove itself. |
| `page` | 50 | **Rows in a page.** Rows of a page of what a link lists when the request names no size. |
| `max_page` | 100 | **Rows in the longest page.** Rows of the longest page a request may ask of a link; a request for more is answered with this many. |
| `answer_tries` | 30 | **An answer is written again.** Times a peer's answer to a Cable is tried again when it could not be written, one look for Cables apart; past it the sender gets no reply and the audit log says so. 0 tries once. |
<!-- schema:record.unex.liaison:end -->

`[secret_prompts]`

<!-- schema:record.unex.secret_prompts:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `device_certificate_lifetime` | 28,800 | **A device certificate lasts.** Seconds a device certificate the gateway signs holds, more than 0. Longer: a stolen device and its certificate answer prompts until it ends or a root revokes it. |
| `nonce_wait` | 60 | **A device proof waits.** Seconds a device has to prove it holds its key after the gateway gave it a nonce, more than 0. Longer: an unused nonce is taken that much later. |
| `nonces_per_person` | 8 | **Device nonces per person.** Nonces one person may hold at once, for devices that are enrolling; at least 1. More: one person holds that many open. |
| `message_bytes` | 80 KiB | **Largest prompt answer.** Bytes of an answer the gateway takes to a prompt: a schema's worth of ciphertext and the words round it, at most coqui-acp's `schema_bytes` and room for the envelope. Larger, or `none`, lets one answer take that much of the gateway. |
| `seen_every` | 15 | **A claimant's read is recorded every.** Seconds between the writes that record a claimant's reads of a Run's prompts (their `seen`), more than 0: a claimant who reads sooner than that leaves the record as it is. It paces writes and bounds nothing, but a Station counts a claimant as present for its own `presence` after the last write, so keep this well below that (a quarter of it). |
<!-- schema:record.unex.secret_prompts:end -->

`[relay]`
Gateways that share a Registry reach each other through it alone: mail, frames and presence rows that each gateway
reads at an interval, one delta read per `poll`, so what the Registry is asked is fixed by these keys and does not
grow with the traffic. Per gateway at the defaults that is about four reads a second and one write every five
seconds while nothing happens. Every key but `mail_ttl` paces the relay or bounds what one gateway holds for it, so none of those is a
report; a `mail_ttl` longer than its default does, since mail (sealed under `relay_key`) sits in the database that
long. A table that cannot work is refused (a count of 0 where nothing could pass or fit, a duration of 0, a
`presence_ttl` shorter than `presence_every`). It applies live. The gateways that are up are listed at
`GET /v1/user/gateways` (`config.read` on `config:unex`).
<!-- schema:record.unex.relay:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `poll` | 0.25 | **The Registry is read every.** Seconds between a gateway's reads of what other gateways left for it in the Registry, more than 0. Shorter answers sooner and asks the Registry more often. |
| `resync` | 60 | **A full read every.** Seconds between a gateway's full reads of what it mirrors, more than 0: the one way it sees a removal. |
| `presence_every` | 5 | **A gateway says it is up every.** Seconds between the writes that say a gateway is up, more than 0. |
| `presence_ttl` | 15 | **A gateway counts as up for.** Seconds after its last presence a gateway still counts as up, at least `presence_every`. |
| `mail_ttl` | 60 | **Mail waits.** Seconds a piece of mail waits for its taker before it is dropped, more than 0. Longer: mail, sealed under the relay key, sits in the database that long. |
| `mail_page` | 256 | **Mail read at once.** Pieces of new mail one read asks for, at least 1; more are read at once the next time. |
| `mail_per_addressee` | 256 | **Mail waiting per addressee.** Pieces of mail one addressee may have waiting, at least 1; a sender past it is refused. |
| `frames_flush` | 0.1 | **Frames are written every.** Seconds between the writes of the frames a gateway holds for another that shows them, more than 0. |
| `frames_rows` | 2,000 | **Frames kept per stream.** Frames the Registry keeps of one stream, and a gateway keeps to write when another starts to watch, from 16 to 65,536 when written. A number an earlier build stored outside that still reads: the gateway starts, says so, and holds a watcher's buffer to those bounds. |
| `frames_bytes` | 4 MiB | **Frame bytes kept per stream.** Bytes of frames kept of one stream, in the Registry and in the gateway, at least 1. |
| `watch_ttl` | 15 | **A watch holds for.** Seconds a gateway's watch of a stream holds without being renewed, more than 0. |
| `hold_ttl` | 30 | **A hold lasts.** Seconds a gateway's hold on a conversation holds without being renewed, more than 0. |
| `gap_wait` | 1 | **A missing frame is waited for.** Seconds a viewer's gateway waits for a frame that another gateway holds before it sends the frames after it with a gap, more than 0. A Station that publishes through several gateways has each frame reach the viewers in order; a frame that does not come is a gap after this. |
| `catch_up` | 5 | **A new viewer waits for earlier frames.** Seconds a viewer who attaches waits for the frames another gateway holds of a Run before it is sent what the gateway has, more than 0. |
| `registry_wait` | 5 | **A count in the Registry waits.** Seconds a login try, a Station proof or a Liaison claim waits for the Registry to count it, more than 0. A Registry that has not answered by then refuses the try (or the proof), as it does one it cannot write, and does not leave the request waiting. |
| `failure_log_interval` | 30 | **Relay failures are logged at most every.** Seconds between two log lines about mail the relay refused, and between two about a Registry that fails; what happens between them is counted and not logged. 0 logs each. |
| `holder_tries` | 3 | **Tries to take what another gateway held.** Times a gateway tries to take a Run's write lease, or a Cable to carry, when who holds it changes meanwhile, at least 1. Past it the other gateway keeps it. With 1, what a gateway that stopped held is not taken over. |
<!-- schema:record.unex.relay:end -->
`[moved_credentials]` finishes the removal of the Registry secrets the gateway made from credentials written in pool
records ([Credentials](agents.md#account-pools)): `universal-exports` sweeps at its own interval, whatever the provider poll
is, and gives up on a value whose removal fails `remove_attempts` times, which it reports.
<!-- schema:record.unex.moved_credentials:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `sweep_every` | 30 | **The sweep runs every.** Seconds between sweeps, more than 0. A sweep retires secrets no pool names, asks the Stations to remove the values of retired ones and deletes their records. |
| `remove_attempts` | 5 | **Removals asked before giving up.** Times the removal of one retired value is asked before the sweep stops asking and reports it, at least 1. More: a value that cannot be removed is asked about for longer; `none` never stops. |
| `mark_tries` | 5 | **Tries to write where a secret is named.** Times the gateway tries to write in a secret's record which record names it, when another change to that secret comes between, at least 1. Past it the person is told to save again. |
<!-- schema:record.unex.moved_credentials:end -->

### Station runtime limits

The `station` record's tables bound and pace one Station's work, and apply live like
the rest of the record, except the tables named [above](#what-stays-restart-only). They follow the [Limits](#limits-the-registry-record) rules: a count or size is a whole
number or `"none"` (no bound); seconds may be fractional; a key left out keeps its default.
Only what cannot work is refused: a queue, page or run count of 0. Values past the defaults are not
reported.

```toml
# a document for `ai6ctl apply --station hq-1`
[scheduler]
check_in = 5                          # check in every 5 seconds instead of 15

[publisher]
queue = 256                           # more lifecycle events held while Universal Exports is slow

[secrets]
max_lease_ttl = 900                   # no lease, green ink or not, outlives 15 minutes

[providers.pty]                       # the pty terminal's configuration when nothing else gives one
read_chunk_bytes = 16384
```

`[providers.<id>]` is the Guatiao configuration a Station hands provider `<id>` when it builds
it with none of its own: handlers, terminals, safe houses and the `local` transport. The other
transports take theirs from the Theater's `access` ([Theaters](theaters.md)), Sources from the
Operation's source settings and the ephemeral Theater provider from the template's `config`. A
Station hands its field runners the `[runner]` table and the `[providers.<id>]` tables
([The field runner](theaters.md#the-field-runner)).

Each provider's bounds and waits are keys of its own, every one defaulting to the value the
provider applied before it was a key; the provider's API header lists them with their units
(`_ms` milliseconds, `_secs` seconds, `_bytes` bytes):

| Provider | Keys |
| --- | --- |
| `claude` | `json_line_bytes`, `csi_bytes`, `tail_lines`, `tail_line_bytes`, `close_wait_ms`, `exit_wait_ms`, `initialize_wait_ms` |
| `codex` | those of `claude` but `initialize_wait_ms`, and `context_file_bytes`, `start_timeout_ms`, `request_timeout_ms`, `mcp_start_wait_ms` (how long a granted MCP server may take to start, 30000), `sandbox_probe_timeout_ms`, `sandbox_probe_lifetime_secs`, `sandbox_error_chars`, `tool_check_lifetime_secs`, `tool_command_timeout_ms`, and `escalation_under_sandbox` (`refuse` or `allow`), and `limit_kinds` (a list of `usage_quota`, `rate_limit`, `credit` and `context_window`; all four by default) |
| `pipe` | `stderr`, `read_chunk_bytes`, `drain_quiet_ms`, `kill_wait_ms`, `stderr_tail_bytes`, `swept_fds`, `tree_scans` |
| `pty` | `read_chunk_bytes`, `drain_quiet_ms`, `kill_wait_ms`, `tree_scans` |
| `git` | `git_timeout_ms`, `measure_every_ms`, `carry_bytes` and `output_bytes` (the most one Git command reads of a repository's own files, 256 MiB, and prints, 512 MiB), `alternates` (directories of repositories a checkout may borrow objects from; one with the same remote need not be named) |
| `copy` | `name_chars` |
| `local` (transport) | `reader_grace_ms` |
| `adb`, `container` (transport settings) | `reader_grace_ms` |
| `ssh` (transport settings) | `connect_timeout_secs`, `exit_grace_ms`, `keepalive_secs`, `keepalive_max` |
| `github`, `gitlab`, `jira` (Source settings) | `request_timeout_secs`, `rate_limit_wait_secs`, `page_size`, `max_pages`, `settling_secs`, and for `github` and `gitlab` `landed_reads` |
| `ephemeral-container` (Theater provider `config`) | `engine_timeout_ms`, `engine_output_bytes` |

`[scheduler]`

<!-- schema:record.station.scheduler:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `event_queue` | 256 | **Events queued per Run.** Events of one Run queued for its event pump; past it the oldest is dropped. |
| `interval` | 0.5 | **Between scheduler rounds.** Seconds between scheduler rounds. |
| `retry_backoff` | 5 | **Retry a failed Mission start after.** Seconds before a Mission whose start failed is tried again; each further failure in a row doubles the wait, up to `retry_backoff_max`. `0` retries on the next round. |
| `retry_backoff_max` | 600 | **Longest wait between start retries.** Seconds the wait between tries of a Mission start grows to, at most. |
| `start_report_after` | 8 | **Failed starts before a Report.** Failed starts of one Mission in a row, each for the same reason, after which the Operation's charge and a person are told in a Report that names the reason and what to do: eight take about ten minutes at the default waits. The tries go on, and the Report closes when the Mission starts. A Mission that waits for a place or an account is not counted. `0` files none. |
| `check_in` | 15 | **Between check-ins with the Registry.** Seconds between the Station's check-ins with the Registry. |
| `lease` | 180 | **A Mission lease lasts.** Seconds a lease on a Mission's brief or Run lasts unless the Station renews it at a check-in. A Station whose check-ins can take longer than this loses its Missions to recovery. |
| `intake_runs` | 3 | **Tries to place a brief.** Times a brief is placed before it is filed as failed. |
| `role_catalog_bytes` | 512 KiB | **Largest role catalog and placement policies.** Bytes of the Agent role catalog and of the placement policies a check-in carries; past it, each is left out. |
| `provider_catalog_bytes` | 512 KiB | **Largest provider catalog.** Bytes of the provider catalog (each loaded provider with its configuration's schema and form) a check-in carries; past it, the schemas and forms are left out. |
| `found_libraries` | 64 | **Most unloaded libraries listed.** Libraries found on the plugin paths but not loaded that a check-in lists for a person to approve; past it, the rest are left out. |
| `claim_progress` | 1,800 | **A claim may make no progress for.** Seconds a Run this Station holds may make no progress (no output, no event with content) before the Station gives its brief back to be placed again; `none` never does. |
| `claim_exclusion` | 900 | **A Station that gave a brief back is left out for.** Seconds a Station that gave a brief back for making no progress is left out when the brief is placed again. |
| `claim_backoff` | 5 | **Retry a failed brief claim after.** Seconds before a brief whose claim the Registry failed with an error is claimed again; each failure in a row doubles the wait, up to `claim_backoff_max`. `0` retries on the next round. Each failure is logged with the Registry's error. A claim that failed because the Registry could not be reached is tried again on the next round once a check-in reaches it. |
| `claim_backoff_max` | 60 | **Longest wait between claim retries.** Seconds the wait between tries of a brief's claim grows to, at most. |
| `start_deadline` | 600 | **A started Run may stay silent for.** Seconds a Run this Station started may send no first event from its harness before it counts as a failed start: the Station gives its brief back to be placed again, this Station included. `none` never does. |
| `control_timeout` | 120 | **A control may take.** Seconds an operator control may take to apply, and the longest the control loop may go without coming round, before the control is rejected back to the operator and the Station reports itself degraded; `none` never does. |
| `shutdown_wait` | 2 | **Wait for each loop when stopping.** Seconds the Station waits for each of its loops when it stops. |
<!-- schema:record.station.scheduler:end -->

`[publisher]`: publication to Universal Exports.

<!-- schema:record.station.publisher:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `request_timeout` | 2 | **Longest request to Universal Exports.** Seconds one request to Universal Exports may take. |
| `queue` | 64 | **Events waiting to publish.** Events waiting for Universal Exports; past it output gives way, oldest first, and a Run's latest state is kept. |
| `terminal_bytes` | 192 KiB | **Terminal output in one frame.** Bytes of terminal output in one published frame. Longer output goes as several, and what Universal Exports states at registration lowers it. With room for its header, the default is the gateway's default `frame_bytes`. |
| `pre_bind_terminal_bytes` | 1 MiB | **Terminal output kept before a Mission binds.** Bytes of terminal output kept for a Run not yet bound to its Mission; past it the oldest goes. |
| `replay_events` | 128 | **Published events kept for replay.** Recently published events kept across all live Runs for a gateway restart. |
| `replay_bytes` | 8 MiB | **Published output kept for replay.** Bytes of published terminal output kept across all live Runs for a gateway restart. |
| `replay_events_per_run` | 32 | **Published events kept for replay per Run.** Recently published events kept for one Run, so a busy Run cannot push another's history out of the replay. |
| `replay_bytes_per_run` | 2 MiB | **Published output kept for replay per Run.** Bytes of published terminal output kept for one Run. |
| `publish_retry_delay` | 0.5 | **Retry a failed publication after.** Seconds before a failed publication is tried again; each try doubles it, up to `retry_max_delay`. |
| `retry_max_delay` | 30 | **Longest pause between tries.** The longest pause between tries, of a publication or of an input or control poll. |
| `refresh_every` | 15 | **Register live Runs again every.** Seconds between registering every live Run again, which is how a gateway restarted during a quiet spell learns of them. |
| `input_retry_delay` | 0.1 | **Retry a failed input or control poll after.** Seconds before a failed input or control poll is tried again; each try doubles it, up to `retry_max_delay`. |
| `control_wait` | 1 | **Control poll held open.** Seconds Universal Exports holds a control poll open; kept under `request_timeout`. |
| `input_wait` | 20 | **Input poll held open.** Seconds Universal Exports holds an input poll open; a keystroke ends it at once, so a long wait costs no delay. The gateway's `max_poll_wait` bounds it. |
| `control_queue` | 16 | **Mission controls queued.** Mission controls queued for the scheduler. |
| `control_report_attempts` | 3 | **Tries to report a control's outcome.** Times the outcome of a control is reported. |
| `gateway_link` | `auto` | **Link to Universal Exports.** Whether the Station holds one link to Universal Exports, proved by the key it enrolled, for its Runs, controls and terminal input. `auto` tries the link and publishes over HTTP while it is down; `on` insists on it and reports a Station that cannot hold it, still publishing over HTTP meanwhile so nothing is lost; `off` never dials. |
| `link_proof_wait` | 10 | **A link must be proved within.** Seconds a link has, from connecting, to prove the gateway's key and be welcomed. |
| `link_heartbeat` | 15 | **Heartbeat on the link.** Seconds between heartbeats on the link; a quiet link whose gateway answers none within `link_heartbeat_misses` of them is taken as lost. |
| `link_heartbeat_misses` | 3 | **Heartbeats the link may miss.** Heartbeats the gateway may leave unanswered before the link is taken as lost. |
<!-- schema:record.station.publisher:end -->

`[sources]`

<!-- schema:record.station.sources:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `poll` | 60 | **Between polls of a Source.** Seconds between polls of a Source whose `interval_secs` is not set. |
| `min_poll` | 10 | **Shortest poll of a Source.** The shortest interval a Source is polled at, in seconds; a smaller `interval_secs` is raised to it, and 0 takes the floor away. |
| `report_every` | 15 | **Report finished briefs every.** Seconds between rounds reporting finished briefs to their Sources. |
| `sleeper_every` | 20 | **Fire Sleepers every.** Seconds between rounds firing Sleepers. |
| `outbox_every` | 5 | **Send the tracker outbox every.** Seconds between rounds sending the outbox of tracker writes. |
| `reply_every` | 60 | **Read new issue comments every.** Seconds between rounds reading new comments on the issues Missions are linked to. |
| `outbox_batch` | 20 | **Outbox entries sent per round.** Outbox entries sent in one round. |
| `send_attempts` | 5 | **Tries to send an outbox entry.** Sends tried before an outbox entry fails. |
| `retry_backoff` | 30 | **Retry a failed send after.** Seconds before a failed send is tried again; each run doubles it. |
| `replies_read` | 10 | **Replies shown of a linked issue.** Stored replies `issue_read` shows of a linked issue, newest first. |
| `reopen_watch_every` | 300 | **Read settled items every.** Seconds between rounds reading the newest settled items again, so a label taken off one is seen and its return reopens it. |
| `reopen_watch` | 20 | **Settled items read per round.** Settled items read in each of those rounds, per tracker instance, newest first; each is one request to the tracker. |
| `read_wait` | 20 | **Wait for a live tracker read.** Seconds one ask for a live tracker read waits at Universal Exports before asking again. |
| `read_bytes` | 16 KiB | **Longest live tracker read asked for.** The most bytes of one live tracker read Universal Exports asks for. |
| `missed_polls` | 3 | **Polls a Source may miss.** Poll intervals a Source may go without a finished poll before the Station is degraded and names it; `none` never flags one. |
| `canary_every` | 900 | **Check a tracker's write path every.** Seconds between checks that each tracker instance still takes writes; `none` never checks. |
| `retry_untold_every` | 60 | **Tell a missed item again after.** Seconds before an item whose charge could not be told of it is told again, each pass of the Headquarters poll tick; `none` tells it again only when the item changes. |
| `poll_deadline` | 120 | **Longest poll of a Source.** Seconds one poll of a Source may run, fetching included, before it is abandoned: the poll is marked failed, the desk goes on to the other Sources, and what the abandoned poll returns later is dropped. `none` waits without end, so one wedged poll stalls every Source. |
| `retry_after_max` | 3,600 | **Longest wait a tracker may ask for.** The longest, in seconds, a Source is left alone after its tracker asked for a wait (a rate limit's `Retry-After`): a longer ask is cut to this. 0 ignores what the tracker asks and polls at the normal interval. |
| `error_bytes` | 1 KiB | **Longest Source failure kept.** Bytes kept of why a Source's poll failed, or why its charge was not told of an item; a longer reason is cut and ends in `…`. `none` keeps it whole. |
<!-- schema:record.station.sources:end -->

`[transports]`

<!-- schema:record.station.transports:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `reprobe_after` | 60 | **Probe a failed Theater again after.** Seconds before a Theater the Station could not reach, or found with a source unavailable, is probed again; each further miss doubles the wait, up to `reprobe_max`. |
| `reprobe_max` | 600 | **Longest wait between probes of a failed Theater.** The longest wait, in seconds, between probes of a Theater that stays unreachable. |
| `report_every` | 300 | **Look a Theater over every.** Seconds between looks over a Theater for its requirements and ambient credentials. |
| `host_probe_wait` | 10 | **Longest look at a host's system.** Seconds the `uname` that names a Theater's system may take, more than 0. A Theater that does not answer in time has no known system for now. Read as the Station starts. |
| `node_offers_wait` | 10 | **Longest wait for a node's offers.** Seconds a Bohío node is given to say what it offers this Station, more than 0. Read as the Station starts. |
<!-- schema:record.station.transports:end -->

`[recovery]`

<!-- schema:record.station.recovery:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `first_reattach_delay` | 5 | **First re-attach try after.** Seconds before the first try to re-attach to a Run; each failed try doubles it. |
| `max_reattach_delay` | 60 | **Longest wait between re-attach tries.** The longest wait between tries, in seconds. |
| `give_up_tries` | 10 | **Tries to give a lease up.** Tries at a Registry step a concurrent renewal can refuse, when the Station gives a lease up. |
| `notes_every` | 15 | **Write a Run's recent events every.** Seconds between writes of a Run's recent events to its record. |
| `probe_timeout` | 30 | **Longest look at a Theater.** Seconds the look at whether a Run's Theater still answers may take. |
| `gate_check_tries` | 3 | **Tries to check a re-attached Run's gate.** Tries at a `check_approval` round trip on the gate of a re-attached Run before it goes on; each failed try waits the first re-attach delay. `0` skips the check, which is reported on the Mission's timeline at each re-attach. |
<!-- schema:record.station.recovery:end -->

`[vetting]`

<!-- schema:record.station.vetting:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `findings` | 16 | Findings kept per verdict. |
| `review_work` | 50 | **Other work a review brief lists.** Other work a review brief lists for the reviewer. |
| `detail_bytes` | 256 | **Longest finding detail.** Bytes of a finding's detail, of the lines a review brief quotes, and of a vetting timeline detail. |
| `phrases` | 256 | **Manipulation phrases per Operation.** Manipulation phrases an Operation may screen for; past it, or past `phrase_bytes`, screened briefs are held. |
| `phrase_bytes` | 256 | **Longest manipulation phrase.** Bytes of one such phrase. |
| `rate_window` | 3,600 | **Rates are counted over.** Seconds of the rolling window hourly rates are counted over. |
| `proposals` | 500 | **Proposals looked at per round.** Pending Mission proposals looked at per Operation each round, within `[registry.limits.proposals] results`. |
| `proposal_request_ttl` | 3,600 | **A proposal's green ink request lasts.** Seconds the green ink request a class authorisation approves for a proposal lasts. |
| `proposal_settle` | 30 | **A proposal waits before it is promoted.** Seconds a proposal waits before M promotes it on its own. |
| `expiry_sweep` | 60 | **Look at rate holds every.** Seconds between looks at rate holds for expiry. |
| `answer_tail_bytes` | 16 KiB | **Review answer searched.** Bytes at the end of a review's answer searched for its verdict; the answer ends the message. |
| `template_age` | 3,600 | **Remember issue templates for.** Seconds a Source's issue templates, read through it, are remembered before they are read again; 0 reads them for every brief that needs them. |
<!-- schema:record.station.vetting:end -->

`[review]`: reviews of Missions' plans and output ([Review](review.md)).

<!-- schema:record.station.review:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `goals_bytes` | 32 KiB | **Goals a reviewer reads.** Bytes of a Mission's brief a reviewer is given. |
| `submitted_bytes` | 32 KiB | **Report a reviewer reads.** Bytes of an Agent's plan or final message a reviewer is given. |
| `diff_bytes` | 64 KiB | **Change a reviewer reads.** Bytes of a Mission's change a reviewer is given; a change cut here says so. |
| `commits` | 100 | **Commits a reviewer is shown.** Commits listed for a reviewer. |
| `reasons` | 16 | **Reasons kept per vote.** Reasons kept from one vote, and told to an author sent back. |
| `reason_bytes` | 1 KiB | **Longest reason.** Bytes of one reason, and of a line a review records. |
| `answer_tail_bytes` | 16 KiB | **Reviewer's answer searched.** Bytes at the end of a reviewer's answer searched for its vote; the vote ends the message. |
| `write_tries` | 16 | **Tries of a contested write.** Times a Station tries a write to a review another Station keeps writing first, before it logs that and leaves it for the next round. |
| `station_window` | 300 | **Handlers reported within.** How recent a Station's check-in must be for the handlers it reports to count when a panel is filled. |
<!-- schema:record.station.review:end -->

`[accounts]`: pool accounts.

<!-- schema:record.station.accounts:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `reset_grace` | 15 | **Wait past a reported reset.** Seconds past a reported reset before a Run parked on a limit resumes. |
| `unknown_use_permille` | 500 | **Use assumed when none is reported.** Thousandths used an account whose provider reported nothing counts as, 0 to 1,000. |
| `claim_ttl` | 60 | **A claim on an account lasts.** Seconds a claim on an account lasts unless the Station renews it at check-in. |
| `limit_horizon` | 691,200 (8 days) | **Longest a limited account stays out.** The longest a limited account is kept out, in seconds, whatever reset time its provider reports. |
| `login_timeout` | 60 | **Longest account login.** Seconds a pool account's login command may take. |
| `models_every` | 3,600 | **Look at the models every.** Seconds between this Station's looks at the models each account and route may use; 0 never looks on its own. |
| `model_probes` | 4 | **Model listings at once.** Accounts and routes a look at the models asks at once; `null` asks every one at once, and 0 asks none, so a look changes nothing. |
| `model_probe_timeout` | 20 | **Longest model listing.** Seconds a look waits for one account's or route's model listing; one that takes longer keeps the list it had before, or is unknown. |
| `renew_every` | 600 | **Between login renewal rounds.** Seconds between the Headquarters Station's rounds over the logins kept in the Registry; 0 runs none. |
| `renew_within` | 3,600 | **Renew a login this long before it ends.** Seconds before a login's known end at which a round renews it: well before its harness's own threshold, so a Run's harness has no reason to. |
| `renew_after` | 518,400 (6 days) | **Renew a login of unknown end after.** Seconds since a login was last renewed at which a round renews it, where its end cannot be read. |
| `renew_timeout` | 120 | **Longest login renewal.** Seconds a login's renewal command may take; never past its lease. |
| `renew_lease` | 300 | **A login's renewal lease lasts.** Seconds a Station holds a login's renewal lease; another may take it after that. |
| `renew_backoff` | 300 | **First wait after a failed renewal.** Seconds before the first retry of a failed renewal; each failure doubles it. |
| `renew_backoff_max` | 21,600 | **Longest wait after a failed renewal.** The longest wait between retries of a failed renewal, in seconds. |
| `renew_attempts` | 5 | **Failed renewals before a person is needed.** Failed renewals in a row before an account is marked as needing a person; `null` never marks one. |
| `host_fetch_bytes` | 1 MiB | **Longest request and answer of a provider's fetch.** Bytes an account provider written in a script may send in one request through the egress the Station lends it, and read of one answer; a request or an answer past it is refused. `null` bounds neither. |
| `host_fetch_timeout` | 30 | **Longest fetch of a provider.** Seconds one request an account provider written in a script makes through the egress the Station lends it may take, connecting and reading the answer included. `null` waits without end. |
| `host_fetch_origins` | `account` | **Addresses a provider's fetch may reach.** Where an account provider written in a script may send a request: `account` (the default) only to the scheme, host and port of the account's own address settings and of its kind's endpoint defaults, or `any` to every address but link-local and cloud metadata ones, which are never reached. With `any` the account's credential can be sent anywhere the Station can reach. |
| `host_secret_lookups` | 8 | **Secret lookups of one provider call.** Secrets one call of an account provider written in a script may ask the host for; past it a lookup answers busy. `null` bounds it. 0 gives a provider no secret. |
| `host_fetches` | 16 | **Fetches of one provider call.** Requests one call of an account provider written in a script may make; past it a fetch answers busy. `null` bounds it. 0 turns fetches off. |
| `host_refusals_audited` | 4 | **Refusals of one provider call audited one by one.** Refused lookups of one call that are audited one by one; the rest are counted in one `account.host.refused.capped` record. `null` audits them all. |
| `script_operations` | 5,000,000 | **Operations of one provider call.** Operations one call of an account provider written in a script may run, at least 1. A provider's call reads a plan's usage, not a computation. Read as the Station starts. |
| `script_time` | 120 | **Longest provider call.** Seconds one call of an account provider written in a script may run, more than 0. Read as the Station starts. |
| `error_bytes` | 512 | **Longest provider error kept.** Bytes of a provider's error that are kept and shown; a longer one is cut and ends in `...`. `none` keeps it whole. |
| `usage_result_chars` | 300 | **Longest usage request result kept.** Characters of the result of a person's request to read an account's usage that are kept; the request says how many were cut. `none` keeps it whole. |
| `login_read_retry` | 60 | **Ask again whose a renewed login is after.** Seconds before a provider that could not say whose a login a Run renewed is (a timeout, a 429, a 5xx) is asked again; until it answers the renewed login is neither kept nor replaced. |
| `login_read_keep` | 3,600 | **Keep a finished Mission's unread login for.** Seconds the home of a Mission that is over is kept for a renewed login whose account the provider could not say; after them the home is removed and that login with it. |
| `login_read_timeout` | 15 | **Longest read of a login's account.** Seconds one read of whose a Claude login is may take, more than 0; past it the login's account stays unknown until the next read. |
| `login_read_bytes` | 256 KiB | **Largest answer to whose a login is.** Bytes read of the provider's answer to whose a login is; a longer answer is not read, and the login's account stays unknown. `none` reads it whole. |
| `usage_reads` | 4 | **Usage reads at once.** Accounts whose usage is read at once before a Run is given one of them, at least 1; the rest wait their turn, so fewer make a start with many accounts slower. |
<!-- schema:record.station.accounts:end -->

`[approvals]`: green ink steps.

<!-- schema:record.station.approvals:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `kind_bytes` | 32 | **Longest green ink step kind.** Bytes of the kind of a step an Agent asks about. |
| `target_bytes` | 256 | **Longest green ink step target.** Bytes of the target of a step an Agent asks about. |
| `classify_nesting` | 4 | **Nesting followed when classifying a command.** How deep nested shells (`sh -c "sh -c ..."`) and git aliases are followed when a command is read; the harness gate gets it in `AI6_GREEN_INK_NESTING`. |
| `checked_steps` | 64 | **Steps checked at once.** Steps one `check_approval` call may ask about. |
| `validate_targets` | `true` | **Refuse step targets that name no decidable object.** Whether a step's target must name what a person can decide on (a pull request as `PR N`, a tag or ref name, an issue as `TRACKER:ITEM`), so a request that echoes garbage is refused when it is filed rather than signed blind. Off, any target without control characters is filed. |
| `enact_on_expiry_for_green_ink` | `false` | **Enact a recommendation when a green ink request expires.** Whether a request for a step that needs green ink may ask, with its `on_expiry` of `enact_recommendation`, to have its recommended option taken as approved when it expires undecided. The expiry then signs it, never a person. The shipped `default` profile asks for `false`; `open` accepts `true`. Checked when the request is filed and again when it expires. |
| `re_asks` | 3 | **Times an expired request is asked again before it parks.** How many times a request with `on_expiry` of `re_ask` is asked again by its expiry before it parks for a person to re-arm. The shipped `default` profile accepts up to 3; `open` accepts any value. |
<!-- schema:record.station.approvals:end -->

`[harness]`: a working directory's harness configuration under `harness.project_settings =
"pinned"`, and a skill Moneypenny's desk installs.

<!-- schema:record.station.harness:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `manifest_file_bytes` | 1 MiB | **Largest harness configuration file.** Bytes of one file of a project's harness configuration. |
| `manifest_bytes` | 16 MiB | **Largest harness configuration.** Bytes of the whole configuration. |
| `manifest_files` | 4,096 | **Files in a harness configuration.** Files in the configuration. |
| `compact_at_tokens` | none | **Compact a conversation at (tokens).** Tokens a long-lived conversation (a charge's, or a standing Mission's resumed Runs) may reach before its next turn starts a fresh session carrying a summary. `none` sets no size bound. |
| `compact_at_cap_percent` | 75 | **Compact a conversation at (percent of the route's token cap).** The same, as a percent of the smallest `token_cap` among its Agent's routes; a route with no cap gives no bound. `none` ignores caps. |
| `compact_wait` | 600 | **Wait for a compaction report.** How long a compaction or clear of a running session may go without its report before it counts as failed and the next step is taken. `none` waits for as long as the harness runs. |
| `compaction` | `in_session` | **How a long conversation is shortened.** What a conversation that reached its size, or filled its model's window, does first. `in_session` compacts it in the running harness, then clears the harness and carries on from a summary, and starts a fresh Run only when neither works; `clear` skips the compaction; `fresh` always starts a fresh Run with a summary. |
| `os_env` | `SystemRoot`, `windir`, `ComSpec`, `PATHEXT` | **Platform variables a harness gets.** Variables of the Station's own environment that every harness gets, none of them secret, unless its roster or loadout `env` sets the name. A harness is started with that `env` alone, and on Windows a process without these cannot start (`SystemRoot` is the one Bun refuses to run without). A name the Station lacks is skipped. Empty passes none. |
| `mcp_tools_timeout` | 20 | **Longest MCP tool listing.** Seconds a request to list an MCP server's tools may take, from starting the server to its last page; one that takes longer stops the server and answers with the reason. `none` waits for as long as the server runs. |
| `mcp_tools_bytes` | 4 MiB | **Largest MCP tool listing.** Bytes of one line an MCP server sends while its tools are listed, and of the listing the Station answers with; a longer one is refused with this setting's name. |
| `interrupt_grace` | 10 | **Time to end an interrupted turn.** Seconds an interrupted charge turn has to end before its harness is closed, more than 0. |
<!-- schema:record.station.harness:end -->

`[overlays]`: reading the [overlays](agents.md#overlays) loadouts and Operations issue, as `ai6
overlay pin` reads them, whether one without a pin is issued, and delivering and preparing them for
a Run. `unpinned = true` is reported, named each time such an overlay is issued.

<!-- schema:record.station.overlays:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `manifest_bytes` | 1 MiB | **Largest overlay manifest.** Bytes of an overlay's `overlay.cfg`, or of one of its `aos` env files. |
| `manifest_depth` | 64 | **Deepest overlay manifest.** Nesting of a manifest's arrays and tables, its top table being the first level. |
| `files` | 4,096 | **Files in an overlay.** Files and directories in one overlay, the excluded names (`.git`, `node_modules`, ...) not counted. |
| `bytes` | 64 MiB | **Largest overlay.** Bytes of one overlay's files together. |
| `file_bytes` | 16 MiB | **Largest overlay file.** Bytes of one file of an overlay. |
| `unpinned` | `false` | **Issue overlays without a pin.** Issue an overlay whose `[overlay.<name>]` has no pin, reporting it as `unpinned` each time; without this such an overlay is refused. |
| `context_bytes` | 24 KiB | **Largest overlay context.** Bytes of the rules, routing and context a Run's overlays add to its initial context together. Past it the Run is refused, naming this setting, rather than its text cut. |
| `fetch_timeout` | 300 | **Longest overlay fetch.** Seconds a fetch of one overlay's Git source may take. |
| `deps_timeout` | 600 | **Longest dependency install.** Seconds installing one overlay's dependency file may take. |
| `step_grace` | 30 | **Wait past an overlay step's limit.** Seconds a Theater, or this host, has past a step's own limit to end what the step started and answer; past them the step fails with no result. |
| `copy_timeout` | 600 | **Longest step of an overlay's copy.** Seconds one step of placing an overlay's copy on a Theater, or of checking it, may take, more than 0; past them the Run is refused. |
| `tools_timeout` | 60 | **Longest look for an overlay's tools.** Seconds a look at a Theater for its overlay directory, its `PATH` and the tools an overlay needs may take, more than 0; past them the Run is refused. |
| `output_bytes` | 1 MiB | **Largest output of an overlay's step.** Bytes of each output stream kept from an overlay's setup, env script or package manager. |
| `knowledge_file_bytes` | 1 MiB | **Largest knowledge file.** Bytes of one knowledge file an overlay serves to a Run; a larger one is skipped. |
| `knowledge_read_bytes` | 64 KiB | **Largest knowledge read.** Bytes of one `kb_read` answer; a longer file is read in lines. |
| `knowledge_rendered_bytes` | 1 MiB | **Largest rendered knowledge file.** Bytes of a knowledge file after its templates are rendered. |
| `knowledge_query_characters` | 1,000 | **Longest knowledge search.** Characters of a `kb_search` query. |
| `knowledge_top` | 100 | **Most knowledge passages.** Passages one `kb_search` may ask for. |
| `knowledge_context_bytes` | 16 KiB | **Largest knowledge call context.** Bytes of the context a `kb_read` call gives a template. |
| `knowledge_context_depth` | 8 | **Deepest knowledge call context.** Nesting of the context a `kb_read` call gives a template. |
| `knowledge_include_depth` | 5 | **Deepest knowledge include.** Nesting of `@path` includes and partials in a knowledge file. |
| `dotagents_pyz` | none | **dotagents for overlay commands.** The `dotagents.pyz` on the Station that runs the `cmds/` of an overlay holding them. An overlay with `cmds/` is refused without it. |
| `dotagents_pin` | none | **Pin of dotagents.** The SHA-256 `dotagents_pyz` must have, `sha256:<hex>`; a mismatch refuses. Without one it is refused unless `unpinned` allows it. |
<!-- schema:record.station.overlays:end -->

`[provision]`: probing and provisioning Theaters.

<!-- schema:record.station.provision:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `probe_timeout` | 60 | **Longest requirements probe.** Seconds the requirements probe, and a resources sample, may take. |
| `command_timeout` | 120 | **Longest provisioning command.** Seconds one provisioning command may take. |
| `name_bytes` | 64 | **Longest required program name.** Bytes of a required program's name; a longer one fails the probe. |
| `version_chars` | 200 | **Longest program version kept.** Characters of a program's version kept from the probe. |
<!-- schema:record.station.provision:end -->

`[secrets]`

<!-- schema:record.station.secrets:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `lease_ttl` | 3,600 | **A secret's lease lasts.** Seconds the leases of a Run's loadout and pool account secrets last. |
| `max_lease_ttl` | 3,600 | **Longest secret lease.** The longest lease, in seconds; a green ink secret's lease lasts as long as its approval, up to it. |
| `min_matched_bytes` | 6 | **Shortest secret looked for.** Secrets shorter than this are not looked for in what an Agent writes outward: a short one would refuse ordinary words. Smaller: more of what an Agent writes is held for a match. |
| `redact_retained` | `true` | **Mask credentials in retained text.** Mask the values a Run was given, and anything shaped like a credential, in the words the Station keeps of it: a charge's logbook, a Mission's reason and report. Off keeps them as the Run said them: a value it was given stays readable there. |
<!-- schema:record.station.secrets:end -->

`[secret_prompts]`

<!-- schema:record.station.secret_prompts:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `poll` | 1 | **Between reads for an answer.** Seconds between the Station's reads of the Registry for the answer to a prompt that waits; more than 0. A pace, not a bound. |
| `presence` | 60 | **A claimant counts as present for.** Seconds after the claimant's last read of a Run's prompts during which they still count as at their device; past it a request is answered `no_one_present`, more than 0. Longer: an Agent keeps asking a device nobody watches. |
| `longest_wait` | 180 | **A prompt waits at most.** The longest a prompt waits for its answer, in seconds, more than 0. Longer: a Run waits that long on a person, and a request stays open to be answered from a device that is lost in the meantime. |
| `message_bytes` | 80 KiB | **Largest prompt message.** Bytes of one message a Station posts to the Registry: a schema and the Agent's words, at most coqui-acp's `schema_bytes` and room for the envelope. Larger or `none`: a larger message can be posted. |
| `pending_per_run` | 8 | **Prompts waiting per Run.** Prompts of one Run waiting at once, at least 1. More or `none`: more requests can wait at once. |
<!-- schema:record.station.secret_prompts:end -->

`[terminal_output]`

<!-- schema:record.station.terminal_output:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `json_line_bytes` | 64 MiB | **Longest line of JSON output.** Bytes of one line of a JSON harness's output held while the rest arrives. |
| `csi_bytes` | 64 | **Longest terminal control sequence.** Bytes of one terminal control sequence before it is read as text. |
<!-- schema:record.station.terminal_output:end -->

`[green_ink]`

<!-- schema:record.station.green_ink:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `gate_timeout` | 30 | **Longest harness gate exchange.** Seconds the harness gate's exchange with the Station may take; the gate gets it in `AI6_GREEN_INK_TIMEOUT`. |
<!-- schema:record.station.green_ink:end -->

`[detached]`: harnesses run detached on another host, over its transport.

<!-- schema:record.station.detached:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `poll` | 0.2 | **Read a detached harness's output every.** Seconds between reads of a detached harness's output. |
| `script_timeout` | 30 | **Longest wrapper script.** Seconds one of the wrapper's scripts may take over the transport. |
| `name_chars` | 64 | **Run name in the wrapper's files.** Characters of the Run's name in the wrapper's file names. |
<!-- schema:record.station.detached:end -->

`[web_proxy]`: the proxy a Mission's web tools go through when the harness runs on the Station's host ([Web tools of a Mission](agents.md#web-tools-of-a-mission)).

<!-- schema:record.station.web_proxy:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `handlers` | `claude` | **Handlers that use the proxy.** The handlers whose Runs go through the proxy: those whose web tool sends its requests through `HTTPS_PROXY`, as measured against the real harness. A Run of any other handler keeps the `assistant web-gate` hook as its only check. |
| `head_bytes` | 16,384 | **Largest request head.** Bytes a request's head (its request line and headers) may take. |
| `head_timeout` | 30 | **Longest wait for a request head.** Seconds a client may take to send its request head. |
| `connect_timeout` | 15 | **Longest connect.** Seconds the proxy may take to connect to one address of a host. |
| `connections` | 64 | **Connections per Run.** Connections one Run's proxy serves at once; a request past it is answered busy. |
| `harness_hosts` | `api.anthropic.com`, `platform.claude.com` | **Hosts a harness reaches for itself.** Hosts a harness reaches for its own work (its model's API) through the proxy like the rest of its traffic: they are checked neither against the Run's `web_hosts` nor against its `web_denied`. The authorities of the endpoints the Station itself puts in the Run's environment (the model's base URL, the Cable and Theater tool endpoints) are such hosts too, and each is listed in the Run's launch report; a URL in an Agent's own environment is not. |
| `connect_ports` | 443, 80 | **Ports a tunnel may reach.** Ports a tunnel (`CONNECT`) may reach; empty allows any port. A harness's own host is not held to them. |
| `tunnel_idle` | 300 | **Longest idle tunnel.** Seconds a tunnel or a relayed request may move no byte before the proxy closes it. |
| `tunnel_total` | 3,600 | **Longest tunnel.** Seconds a tunnel or a relayed request may last in all. |
| `station_connections` | 512 | **Connections on the Station.** Connections every Run's proxy may hold at once on this Station; one past it is answered busy. |
| `accept_backoff` | 0.05 | **Wait after a failed accept.** Seconds a proxy waits after a failed `accept`, doubling at each failure in a row. |
| `accept_backoff_max` | 5 | **Longest wait after a failed accept.** The longest, in seconds, that wait grows to. |
| `lookup_timeout` | 10 | **Longest lookup.** Seconds a name lookup, and the wait for a lookup slot, may take. |
| `lookups` | 16 | **Lookups at once.** Name lookups the Station's proxies make at once. |
| `refusal_report_every` | 60 | **Between refusal reports.** Seconds between the reports of a Run's refused requests: each is one Mission timeline entry and one audit record, with the refusals since the last counted in it. |
<!-- schema:record.station.web_proxy:end -->

`[runner]`: field runners, and the Station's side of them.

<!-- schema:record.station.runner:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `pump_poll` | 0.25 | **Check whether to stop after waiting.** Seconds a runner waits for a harness's next event before it checks whether to stop. |
| `feed_poll` | 0.05 | **Look for spooled events every.** Seconds between a runner connection's looks for spooled events to send. |
| `replay_batch` | 256 | **Spooled events taken at once.** Spooled events a runner connection takes from the spool at once. |
| `keep_ended` | 604,800 (7 days) | **Keep an ended Run for.** Seconds an ended Run is kept by its runner. |
| `cable_request_bytes` | 4 MiB | **Largest request through the Cable relay.** Bytes of one request through a runner's Cable relay. |
| `cable_connect_timeout` | 10 | **The Station reaches its Cable endpoint within.** Seconds the Station may take to reach its own Cable endpoint for a request a runner relays. |
| `cable_streams` | 64 | **Cable relay requests open at once.** Requests through a runner's Cable relay the Station answers at once for one Run; past it a request is refused until one ends. |
| `read_wait` | 1 | **One read of a Run waits.** Seconds one read by the Station of a runner's Run waits for an event. |
| `connect_timeout` | 5 | **`ai6 runner connect` reaches the runner within.** Seconds `ai6 runner connect` may take to reach the runner's loopback port. |
| `answer_wait` | 10 | **A runner answers its authentication within.** Seconds a runner that accepted `ai6 runner connect` has to answer its authentication. |
| `start_wait` | 30 | **A started runner answers within.** Seconds a started runner has to answer. |
| `start_margin` | 30 | **Extra time to start over a transport.** Seconds starting a runner over a transport may take past `start_wait`. |
| `start_poll` | 0.05 | **Look at whether a started runner serves every.** Seconds between looks at whether a runner started on this host serves yet. |
| `terminal_poll` | 0.2 | **One read of the connect terminal waits.** Seconds one read of `ai6 runner connect`'s terminal waits before it checks whether to stop or give up. |
| `superseded_close_wait` | 0.2 | **Keep a superseded connection open for.** Seconds a connection another one took a Run from stays open, so the notice saying so is written before the socket closes under it. |
| `retry_pause` | 0.1 | **Shortest pause between tries at a runner.** Seconds at least between the Station's tries at a runner it cannot reach. |
<!-- schema:record.station.runner:end -->

`[api]`: the Station's own HTTP API.

<!-- schema:record.station.api:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `refused_body_drain_bytes` | 64 KiB | **Refused request body read.** Bytes of a refused request's body the Station's own API reads before it answers. |
| `audit_reads` | `true` | **Audit reads of Mission data on the Station API.** Whether a read of a Mission's data through the Station's own API (the Mission, and its Cable inbox and held list) is written to the audit log before it is answered. Off, such a read leaves no record. |
| `ready_answer_life` | 5 | **Ready answer kept.** How long the Station keeps its answer to `GET /ready`, so a probe asks the Registry no more often than that; 0 asks on every probe. |
| `event_wait` | 30 | **Longest wait for a Run's next event.** The longest a request for a Run's next event waits for one, in seconds; a request that asks for more is answered with none after this. 0 answers every request at once. |
<!-- schema:record.station.api:end -->

`[audit]`

<!-- schema:record.station.audit:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `names_detail_chars` | 240 | **Secret names a credential event lists.** Characters of the secret names a credential timeline event lists. |
| `target_bytes` | 512 | **Longest refused configuration target.** Bytes of a refused configuration's audit target. |
<!-- schema:record.station.audit:end -->

`[theaters]`

<!-- schema:record.station.theaters:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `ephemeral_name_bytes` | 100 | **Longest ephemeral Theater name.** Bytes of an ephemeral Theater's name; a longer one is cut and given a digest. |
<!-- schema:record.station.theaters:end -->

`[theater_tools]`: the `theater_*` tools of a remote-hands Run.

<!-- schema:record.station.theater_tools:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `output_bytes` | 256 KiB | **Output `exec` returns.** Bytes of each stream of a command's output the Theater tool `exec` returns. |
| `read_bytes` | 256 KiB | **What `fs_read` returns.** Bytes `fs_read` returns. |
| `timeout` | 120 | **A command may take.** Seconds a command of the Theater tool `exec` may take. |
| `max_timeout` | 3,600 | **Longest a command may ask for.** The longest a command may ask for, in seconds. |
| `git_timeout` | 30 | **A git command may take.** Seconds each git command the tools run for green ink may take. |
| `take_over_wait` | 30 | **A take-over hook may take to start.** Seconds a Run whose harness's own tools are taken over waits, before its first message, for the harness's hook to report that it is in force; past it the Run does not start. None waits as long as it takes. A Run never goes on without the take-over. |
| `client_margin` | 30 | **Harness waits past a command's limit.** Seconds a harness waits for a Theater tool past `max_timeout`, so the tool's own limit answers before the harness gives up. Read as a Run starts. |
<!-- schema:record.station.theater_tools:end -->

`[head_of_station]`

<!-- schema:record.station.head_of_station:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `listed_changes` | 20 | **Safe house changes in one report.** Changes of a kept safe house listed in one report. |
| `survey_entries` | 500,000 | **Directory entries one survey walks.** Directory entries one survey of a safe house walks before it reports a partial size. |
| `reason_bytes` | 2,000 | **Longest reason for a safe house deletion.** Bytes of the reason the charge gives when it asks to delete a safe house; longer is cut. |
| `audit_target_bytes` | 500 | **Longest provisioning audit target.** Bytes of what a provisioning audit record names; longer is cut. |
| `dark_window` | 86,400 (a day) | **How far back a dark Station is looked for.** Seconds back from now in which a Station that checked in and has not since is reported gone dark by M's charge, more than 0. |
<!-- schema:record.station.head_of_station:end -->

`[charges]`: what a charge's logbook keeps of a turn ([Charges](charges.md)).

<!-- schema:record.station.charges:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `said_bytes` | 1 KiB | **Longest answer kept of a turn.** Bytes of what a charge said that its logbook keeps of one turn; a longer answer is cut and the entry says how many bytes were left out. `none` keeps it whole. |
| `tool_error_bytes` | 300 | **Longest tool error quoted.** Bytes of the first failed tool call's error that a failed turn quotes; a longer one is cut and says how many bytes were left out. `none` quotes it whole. |
| `failure_chars` | 1,024 | **Longest turn failure kept.** Characters of how a charge's failed turn ended that its record keeps; a longer text is cut and says how many characters were left out. `none` keeps it whole. |
| `unanswered_window` | 604,800 (7 days) | **Tell of unanswered green ink for.** Seconds an expired green ink request nobody answered is told to the charges, more than 0; an older one stays parked and is told no more. |
| `detail_entries` | 10 | **Logbook entries `charge_detail` shows.** Entries of a charge's logbook `charge_detail` shows, newest first; the answer says how many it left out. `none` shows them all. |
| `heal_log_lines` | 40 | **Log lines a heal reads.** Lines of a dark Station's log a heal reads, at least 1. |
| `heal_report_lines` | 12 | **Log lines a heal's Report quotes.** Of the lines a heal read, the last ones its Report quotes; the Report says how many it left out. `none` quotes them all. |
| `heal_answer_wait` | 45 | **Wait of `station_heal` for a heal.** Seconds `station_heal` waits for a heal before it answers that the heal goes on, more than 0. A harness gives a tool call 60 seconds when nothing sets it: a longer wait than that can end in the harness's own timeout. |
<!-- schema:record.station.charges:end -->

`[safehouses]`: what a Station keeps when a safe house is rolled over to a new one.

<!-- schema:record.station.safehouses:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `rollover_reason_chars` | 240 | **Longest refusal kept in a rollover record.** Characters of a provider's refusal that a rollover record keeps; the record says how many were cut. `none` keeps it whole. |
<!-- schema:record.station.safehouses:end -->

`[oversight]`: what an Operation's charge reads of its Operation ([Charges](charges.md#reading-the-operation)).

<!-- schema:record.station.oversight:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `page` | 25 | **Items in a page.** Items in a page when the charge names no limit, at least 1. |
| `max_page` | 200 | **Most items a page may ask for.** The most items a page may ask for. |
| `scan` | 20,000 | **Briefs one search reads.** The most briefs one search reads from the Registry; a Mission beyond them is not found. |
| `text_bytes` | 16 KiB | **Longest text read or searched.** Bytes of a brief, an outcome or a search text; a longer brief or outcome is cut and says so. |
| `missions_page` | 50 | **Missions in a compartment listing.** Missions another Operation's list gives a Run with a compartment when it names no number, at least 1; a number it names is held to `max_page`. |
<!-- schema:record.station.oversight:end -->

`[attach]`: people attached to a live Run through [a charge's or a Mission's attach](charges.md#attaching-to-a-charges-run).

<!-- schema:record.station.attach:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `history_frames` | 1,000 | **Frames kept for a client that attaches.** Frames of a Run's history kept to replay to a client that attaches; the oldest go first. |
| `clients` | 16 | **Clients attached to a Run.** Clients attached to one Run at once. |
| `client_backlog` | 1,024 | **Frames queued for a client.** Frames queued for one attached client; one that falls further behind is let go and attaches again. |
| `waiting_prompts` | 32 | **Prompts waiting for a turn.** Prompts of people waiting for a Run's turn to end; past it a prompt is refused. |
| `permission_wait` | 600 | **A permission request waits.** Seconds a permission request waits for an attached person before it is decided as it would be with nobody attached. |
| `delivery_frames` | 64 | **Frames in one delivery.** Frames of one Run a delivery to Universal Exports carries at most. |
| `delivery_attempts` | 5 | **Tries to deliver frames.** Tries to deliver a batch of frames before the client is let go. |
| `command_wait` | 20 | **Longest wait for a client's request.** Seconds a poll of Universal Exports for clients' requests waits. |
| `retry_delay` | 1 | **Pause after a failed call.** Seconds between tries after a poll or a delivery failed. |
| `call_margin` | 30 | **Longest call.** Seconds one call to Universal Exports may take besides a poll's wait. |
| `poll_slice` | 0.25 | **Between looks while waiting.** Seconds between looks, by something that waits, at whether it should go on: a permission request at who is still attached, a client's delivery at whether the Station stops. |
| `pause_slice` | 0.05 | **Between looks while pausing.** Seconds between looks at whether the Station stops, while pausing after a failed call. |
<!-- schema:record.station.attach:end -->

`[probes]`: how the Station reads a Mission's deliverables back, and what it checks of a Run's
report ([Deliverables](missions.md)).

<!-- schema:record.station.probes:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `git_timeout` | 30 | **Longest git probe.** Seconds a `git` read of a remote may take before the branch or commit is reported unread. |
| `http_timeout` | 20 | **Longest HTTP probe.** Seconds an HTTP request for an artifact may take. |
| `tracker_timeout` | 30 | **Longest tracker probe.** Seconds a read of a tracker item and its comments may take. |
| `file_timeout` | 5 | **Longest file probe.** Seconds a look at a file in a Mission's working directory may take. |
| `comments` | 100 | **Comments a probe reads.** Comments of a tracker item a probe reads, the latest. |
| `retry_after` | 60 | **Probe retried after.** Seconds before a probe that could not run (a remote that did not answer, a tracker with no credential) is tried again while its Mission is verifying. Such a finding is `unknown`: it is never taken for a deliverable that is missing. |
| `claims` | 16 | **Claims read from a report.** Claims of one kind (branches pushed, bases merged into, files written, requests opened) read from a Run's report, at least 1; the timeline says how many more were not read. `none` reads them all. |
<!-- schema:record.station.probes:end -->

`[ledger]`: the Run ledger the Station keeps in the Registry ([Run ledger](missions.md#run-ledger)).
Turning `redact_issued_secrets` off is reported when the Station starts.

<!-- schema:record.station.ledger:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `keep` | `true` | **Keep Run ledgers.** Whether the Station keeps each Mission's Runs' prompts and answers in the Registry as the Runs go, in the standard history format. |
| `batch_lines` | 32 | **Ledger lines per write.** Lines gathered before they are written to the Registry; a Station killed mid-turn loses at most this many, and the seconds below. |
| `batch_wait` | 2 | **Longest wait before a ledger write.** Seconds the oldest gathered line waits before the batch is written. |
| `redact_issued_secrets` | `true` | **Redact issued secrets in ledgers.** Whether the values of the secrets the Station issued to a Run (its environment, at least `[secrets] min_matched_bytes` long) are replaced in the ledger, which records how many it replaced. Off keeps them as the Run saw them: anyone who can read the ledger can read them. |
| `seed_bytes` | 384 KiB | **Ledger given to a new Run.** Bytes of a Mission's ledger a new Run is given, its newest whole turns after the latest compaction summary; the rest is left out, said so in the loss report, and the Run is asked to compact first. `none` gives it the whole current context. |
| `seed_new_runs` | `true` | **Start new Runs from the ledger.** Whether a Run that continues a lost one, moves to another route or is moved by a person starts from the Mission's ledger. Off, it gets the hand-off note alone. |
| `compact_first` | `true` | **Compact a seeded Run first.** Whether a Run started from a ledger larger than `seed_bytes` is asked to compact as its first turn, with the harness's own command, before it takes its brief. Off, it starts with the newest turns and the brief at once, and its context says the rest was left out. |
| `bytes_per_token` | 4 | **Ledger bytes per token.** Bytes of ledger text the Station counts as one token when it tells a seeded Run's compaction how large the history is. History text runs about four bytes to a token in English and fewer in other scripts and in code; a smaller value counts a larger history. |
| `subagents` | 64 | **Subagents kept per turn.** Subagents of one turn the ledger keeps of what the harness reports; the rest are left out and counted in the turn's `truncated`. `none` keeps every one. |
| `subagent_text_bytes` | 2 KiB | **Longest subagent answer kept.** Bytes of what one subagent answered that the ledger keeps; a longer answer is cut and counted in the turn's `truncated`. `none` keeps it whole. |
| `held_lines` | 100,000 | **Ledger lines held for the Registry.** Lines of one Mission's ledger held while the Registry refuses them, at least 1; past it the oldest go, and a line in the ledger says how many. `none` holds them all, in memory. |
<!-- schema:record.station.ledger:end -->

`[peers]`: how other Stations pair with this one, and how the peer listener bounds its
connections. Where the listener binds stays in the bootstrap file's `[station.peers] listen`.
`pin = true`, `pin_attempts > 1`, `invitation_uses > 1` (or `none`), a `pin_ttl` or `device_ttl`
longer than 600 seconds (or `none`), and an `invitation_ttl` longer than 86,400 seconds (or
`none`) are reported, confirmed when saved through Universal Exports and logged at start and on
change. `handshake_timeout` takes effect on the next connection; the other keys restart the
Station's peer listener loop itself without restarting the Station.

<!-- schema:record.station.peers:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `invitation` | `true` | **Pair by invitation.** Whether a Station may join with an invitation (`ai6 peer invite`). |
| `device` | `true` | **Pair by device flow.** Whether a Station may join by the device flow, waiting for an operator here to approve the code it shows. |
| `pin` | `false` | **Pair by PIN.** Whether a Station may join with a Station-shown PIN (`ai6 peer pin`) or a joiner-shown PIN. The PIN is a short secret, with `pin_attempts` as its only guard. |
| `pin_ttl` | 600 | **A PIN lasts.** Seconds a shown PIN lasts; `none` lasts until replaced. |
| `device_ttl` | 600 | **A device code waits.** Seconds a device-flow code waits for the operator; `none` waits for ever. |
| `pin_attempts` | 1 | **Tries for a PIN.** Tries one shown PIN allows before it is spent; with more than 1, a guess has that many chances. |
| `invitation_uses` | 1 | **Uses an invitation allows.** Maximum uses one invitation may allow; `none` sets no upper bound. |
| `invitation_ttl` | 86,400 (a day) | **Longest invitation lifetime.** Seconds an invitation may remain valid at most; `none` sets no upper bound. |
| `max_connections` | 256 | **Connections at once.** Connections served at once on the listener; more are closed unanswered. |
| `handshake_timeout` | 10 | **Handshake time.** Seconds a connection has to finish its TLS handshake, and that `ai6 peer ping` waits for what the other Station says. |
| `rotate_margin` | 2,592,000 (30 days) | **Renew identity before expiry.** Seconds before its certificate ends that this Station makes a successor and announces it to the Stations that accepted it. |
| `rotate_check` | 3,600 | **Identity check interval.** Seconds between this Station's looks at whether its certificate is due and its peers have the successor. |
| `retire_after` | 604,800 (7 days) | **Old certificate stays accepted.** Seconds a peer's old certificate stays accepted here after its successor is promoted. Longer: a leaked old key works that much longer. |
| `require_approval` | `false` | **Approve successor certificates.** Whether a peer's successor certificate waits for an operator here before it is accepted, instead of being promoted by the first handshake that proves it. |
| `switch_without_peers` | `false` | **Switch without unreached peers.** Whether a Station switches to its successor certificate while a peer it has no address for (and that has not connected to it) has not been handed it. That peer then refuses the Station until an operator pairs it again. |
| `join_timeout` | 900 | **A pairing may take.** Seconds a pairing may take as a whole, a joiner's wait for an operator's approval included, more than 0. A longer wait keeps a join open that much longer. |
<!-- schema:record.station.peers:end -->

`[node]`: the [Bohío node](stations.md#the-stations-bohio-node) this Station's host serves
(`ai6 theater serve`, or the Station itself when no service holds the node lock): where it listens,
which nodes it keeps a link to (`gateway`, or a Station ID), the service units and the release
directory the repair commands act on, how often it reads the grants in the Registry, and how much
audit it spools while the Registry is dark. The node reads the table when it starts and keeps the
last good copy in `<state>/node/settings.json`, so it starts when the configuration provider is
dark; a change applies at its restart.

<!-- schema:record.station.node:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `listen` | none | **Node listeners.** Further endpoints the node listens on, each one a Bohío endpoint (`tcp://ADDRESS:PORT`), beside the Station's own ports: a Bohío link is also accepted on the Station's API and peers ports (first byte `0x00`), so none is needed. Empty opens no port of the node's own. |
| `dial` | `gateway` | **Nodes this one dials.** What this node keeps a link to: `gateway` (the Universal Exports this Station publishes to, through which every Station and person the node's grants let in reaches it, also while its Station is stopped) or the ID of a Station whose node listens. A host that cannot take inbound connections lists `gateway` and publishes no endpoint; a Station that does not publish keeps no such link. |
| `station_unit` | see meaning | **Station service.** The service unit (Linux) or scheduled task (Windows) that runs the Station. Default: none, which is the platform's usual name, `ai6-station.service` or `AI6 Station`. |
| `node_unit` | see meaning | **Node service.** The service unit (Linux) or scheduled task (Windows) that runs the node. Default: none, which is the platform's usual name, `ai6-theater.service` or `AI6 Node`. |
| `restart_request` | see meaning | **Restart request file.** The file the node makes, empty, to have the Station's service restarted, on a Linux host where the node's account may not ask the service manager: a unit of the host's administrator watches for it, removes it and restarts the Station's service. The node's own service then has `Restart=always`, since the node restarts by ending. Default: none, which asks the service manager. |
| `restart_request_wait` | 100 | **Restart request wait.** Seconds a restart asked for with `restart_request` has, from the file being made to the Station's service running as a new process. More than the service's stop may take, and less than `host_wait`, so that Headquarters reads the answer. |
| `install_dir` | see meaning | **Release directory.** The directory that holds the Station's releases, `current` and `node`. Default: none, which leaves installing and rolling back a release unsupported on this host. |
| `releases_keep` | 3 | **Releases kept.** How many releases stay installed, besides the ones `current` and `node` name. |
| `health_wait` | 120 | **Release health wait.** Seconds a new release has to show its Station up and checking in before it is rolled back. |
| `refresh` | 30 | **Grant refresh.** Seconds between the node's reads of the grants in the Registry. A grant removed there ends at the next read; the last good copy answers while the Registry is dark. |
| `repair_request_life` | 86,400 (a day) | **Repair request life.** Seconds a request for a person's decision on a repair of a Station's host waits; one nobody decided by then is not taken. |
| `spool_max` | 10 MiB | **Audit spool.** Bytes of audit records the node keeps on disk while the Registry is dark; past it the oldest go and the count is recorded. `none` keeps them all. |
| `headquarters_grant` | `true` | **Headquarters default grant.** Whether Headquarters holds the default grant on this node (`info`, files under the roots below, `exec`, `shell`, `session`). Off, Headquarters holds only what a person's grant says. |
| `file_roots` | none | **Default file roots.** Directories, besides the Station's log directory and the release staging directory (`<install_dir>/incoming`), that the default grant's file operations reach. The Station's state, identity and configuration directories and the installed releases are never default roots: nothing a peer can write there is believed. |
| `cache_life` | 86,400 (a day) | **Grant cache life.** Seconds the node's last good copy of the Registry's grants answers while the Registry cannot be read; past it only the grants made on the host answer. |
| `clock_skew` | 300 | **Allowed clock skew.** Seconds a document of the Registry may be signed ahead of this node's clock before the node leaves it out: the allowed difference between the signer's clock and this node's. A signature further ahead would hold its document's place against every later one. |
| `strangers_kept` | 64 | **Strangers kept.** Keys that proved themselves and were refused that the node remembers. |
| `stranger_window` | 60 | **Stranger audit window.** Seconds over which refused keys from one source are counted into a single audit record. |
| `audit_queue` | 1,024 | **Audit queue.** Audit records the node queues before it refuses what asks to be audited. |
| `command_audit_bytes` | 2 KiB | **Audited command bytes.** Bytes of a command the audit record keeps whole; a longer one is kept to this length beside the SHA-256 of all of it. |
| `health_stable` | 3 | **Release health check-ins.** Consecutive check-ins a new release's Station must make, with its process restarted, before the release counts as healthy. |
| `host_wait` | 120 | **Host command time.** Seconds a command asked of a host runs when the asker names no limit. |
| `host_output` | 256 KiB | **Host command output.** Bytes of each output stream a command asked of a host keeps. |
| `answer_grace` | 2 | **Repair answer grace.** Seconds the node waits after answering a repair before it restarts a service, so the answer leaves first. |
| `first_byte_wait` | 10 | **First byte time.** Seconds a connection to a port the Station shares with its node (the API port, and the peers port) has to send its first byte, which tells a Bohío link from HTTP and from TLS; a silent connection is closed. |
| `first_byte_waiting` | 256 | **Silent connections.** Connections to the API port that may be waiting to send their first byte at one time; past it the one that has waited longest is closed. The peers port has `[station.peers] max_connections`. |
<!-- schema:record.station.node:end -->

The `cables` record takes `grants`, `inbound` and `channels`, and the relay's limits:
`max_fanout` (Agent Runs one broadcast may reach, default 100), `sender_rate` and
`sender_burst` (sends a second and burst per sending Agent, 2 and 20), `scope_rate` and
`scope_burst` (per target scope, 10 and 50), `body_bytes` (UTF-8 bytes of a Cable's body,
16 KiB; `"none"` takes the bound away), `max_ttl` (the longest lifetime a sender may ask for,
in seconds, 86,400; `"none"` for no bound) and `default_ttl` (the lifetime of a Cable that
asks for none, 900, within `max_ttl`). Each must be positive. Universal Exports reads
`body_bytes` and `default_ttl` when it starts, to refuse a Cable Moneypenny proposes with a
longer body and to tell the person how long one that names no lifetime lasts.
`cross_operation` says what it takes for a Cable to reach another Operation: `"compartments"`, the
default, asks a [compartment](compartments.md#cables) as well as the grants; `"station_grants"`
asks the grants alone, logged at start and reported at check-in.

### Moneypenny's limits

Three tables of the `assistant` record bound and pace Moneypenny. They follow the
[Limits](#limits-the-registry-record) rules: a count or size is a whole number or `"none"` (no bound); seconds may
be fractional; a key left out keeps its default. Each bound past its default (larger,
or no bound) is reported, logged by every Station and
listed at its check-in with what else of the record is reported:
`assistant.desk.live = none (default: 4)`. The keys that only pace work
(`token_margin`, the waits, retries and margins, `report_attempts`, `unlocked_stale`,
`token_reuse_margin`, `sweep_every`, `shared_base_wait`) are never reported. Only what
cannot work is refused: a message, context, event count, job size, conversation, live
conversation or socket bound of 0, no report run, an event buffer of 0, a sweep every 0
seconds.

```toml
# agents.toml
[assistant.limits]
message_bytes = 65536                 # longer messages; reported

[assistant.desk]
live = 8                              # more harnesses on each Station; reported
idle = 300                            # close an idle harness after five minutes

[assistant.gateway]
conversations_per_person = 50
token_ttl = 1800
```

`[assistant.limits]`: what passes between Universal Exports and a Station, which both check.
A Station reads it for each job and harness start;
Universal Exports when it starts.

<!-- schema:record.assistant.limits:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `cable_grants` | 64 | **Operations with Cables in one job.** Operations one job grants Cable actions in. |
| `message_bytes` | 32 KiB | **Longest message.** Bytes of one job's message; Universal Exports refuses a person's longer message. |
| `context_bytes` | 32 KiB | **Standing context and recap.** Bytes of a job's standing context and recap together; a recap stays under half. |
| `event_bytes` | 64 KiB | **Longest reported event.** Bytes of one reported event's text; longer text is cut. |
| `events` | 64 | Events in one report. |
| `change_bytes` | 64 KiB | **File content in one commit.** Bytes of file content in one commit. |
| `change_files` | 32 | Files in one commit. |
| `commit_message_bytes` | 4 KiB | **Longest commit message.** Bytes of one commit's message. |
| `shared_bases` | 32 | **Shared change bases.** Shared-change bases one event carries, and Universal Exports keeps for one conversation until their calls arrive. |
| `skills` | 64 | **Skills in one job.** Skills one job gives her. |
| `personal_walk` | 10,000 | **Files looked at per turn.** Files of her personal folder looked at to name what a turn changed. |
| `page_file_bytes` | 8 MiB | **Largest file read for a page.** Bytes of one file the Station reads to publish a page. |
| `page_files` | 200 | **Files read for a page.** Files the Station reads to publish one page. |
| `page_bytes` | 16 MiB | **All the files read for a page.** Bytes over all the files of one page the Station reads. |
| `images` | 4 | **Images in one message.** Images one message carries. |
| `image_bytes` | 5 MiB | **Largest image in a message.** Bytes of one image a message carries. |
| `turn_cost_micro_usd` | none | **Spend in one turn (millionths of a dollar).** Millionths of a dollar one turn of hers may spend, retries included; past it the turn is stopped and she says so. Default: no bound. |
| `conversation_cost_micro_usd` | none | **Spend in one conversation (millionths of a dollar).** Millionths of a dollar one conversation may spend in all; past it a message is refused with the reason. Default: no bound. |
<!-- schema:record.assistant.limits:end -->

`[assistant.desk]`: how each Station's desk runs her harnesses. Read for each job and harness
start; `known` and `report_queue` at each use; `job_wait`,
`job_bytes`, `job_retry`, `call_margin`, `report_attempts` and `report_retry` at each poll or
report; `unlocked_stale` when the desk starts.

<!-- schema:record.assistant.desk:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `idle` | 600 | **Close an idle harness after.** Seconds a harness waits for the next message, or writes nothing while answering, before it is closed; `"none"` keeps it. |
| `live` | 4 | **Harnesses on one Station.** Harnesses a Station runs or starts at once; past it a message is refused and another Station is asked. |
| `token_margin` | 120 | **Restart before a token expires.** Seconds before its tool token expires that a running harness is restarted with the job's; a job with another token restarts it whatever is left. |
| `job_wait` | 1 | **Job poll held open.** Seconds Universal Exports holds a job poll open. |
| `job_bytes` | 256 KiB | **Largest job.** Bytes of one job as Universal Exports sends it. |
| `call_margin` | 2 | **Extra time for a request.** Seconds a request to Universal Exports may take past what it waits for. |
| `job_retry` | 0.5 | **Retry a failed job poll after.** Seconds before a failed job poll is tried again, and the least between polls when Universal Exports answers early. |
| `report_queue` | 256 | **Reports waiting to be sent.** Ordinary reports (her text, her tool calls) waiting to be sent; past it the newest are dropped. |
| `report_attempts` | 3 | **Tries to send a report.** Times a report is sent before it counts as lost. |
| `report_retry` | 0.2 | **Retry a report after.** Seconds between tries of a report that did not reach Universal Exports. |
| `known` | 1,024 | **Conversations remembered for a resume.** Conversations whose Run the desk remembers for a resume. |
| `close_wait` | 10 | **Wait for a closing harness.** Seconds a message waits for the conversation's closing harness. |
| `limit_fallback` | 1,800 | **Out for this long at a limit with no reset time.** Seconds a route or account stays out when a harness reports a limit with no reset time. |
| `remove_retry` | 2 | **Retry removing a directory for.** Seconds removing a closed harness's directory is tried again. |
| `unlocked_stale` | 3,600 | **Sweep abandoned directories after.** Seconds before a directory of working directories left without its lock, or a lock without its directory, is swept. |
| `clone_timeout` | 120 | **Longest clone.** Seconds a clone of one of her repositories may take. |
| `clone_bytes` | 512 MiB | **Largest clone.** Bytes a clone of one of her repositories may hold on disk, then it is given up and removed. |
| `save_bytes` | 16 MiB | **Largest save of her work.** Bytes one save of her work in her personal folder may commit; past it nothing is saved and she is told. |
| `held_cables` | 32 | **Cables held per conversation.** Cables one conversation holds for the person's confirmation; past it a send is refused, and nothing the person has not seen to is dropped to make room. |
| `held_cable_ttl` | 3,600 | **A held Cable waits.** Seconds a Cable held for the person's confirmation waits before it is dropped. |
| `page_upload_timeout` | 60 | **Longest page file upload.** Seconds sending one file of a page to Universal Exports may take. |
<!-- schema:record.assistant.desk:end -->

`[assistant.gateway]`: how Universal Exports keeps her conversations. Read when it starts.

<!-- schema:record.assistant.gateway:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `conversations_per_person` | 20 | **Conversations per person.** Conversations kept for one person; the oldest goes first. |
| `conversations` | 2,000 | **Conversations in all.** Conversations kept in all. |
| `conversation_age` | 604,800 (7 days) | **Keep an untouched conversation for.** Seconds a conversation is kept untouched. |
| `conversation_entries` | 500 | **Entries per conversation.** Entries kept per conversation. |
| `conversation_bytes` | 1 MiB | **Entries kept per conversation, in size.** Bytes of entries kept per conversation; the oldest go first. |
| `person_bytes` | 4 MiB | **Entries kept per person, in size.** Bytes of entries kept per person; a person's views go first. |
| `live_per_person` | 2 | **Live conversations per person.** One person's conversations with a harness running or an answer pending; the least recently used idle harness is closed to make room. |
| `tool_calls_per_minute` | 120 | **Tool calls a minute.** Tool calls one conversation makes in a minute. |
| `token_ttl` | 3,600 | **A tool token lasts.** Seconds a tool token given to a harness is accepted; past it, while that harness's answer runs and its Station was heard from within `answer_deadline`, until the person stops it. |
| `token_reuse_margin` | 600 | **Keep a token if it still has.** Seconds a token must still have to be given to the next message; kept above `[assistant.desk] token_margin`. |
| `answer_timeout` | 60 | **A Station takes up a message within.** Seconds a Station has to take up a message before another is asked. |
| `answer_deadline` | 600 | **Give up on a silent answer after.** Seconds an accepted message may go without word from its Station before it is given up. |
| `proposal_ttl` | 3,600 | **A proposal waits.** Seconds a proposal waits for the person's confirmation. |
| `proposals` | 32 | **Proposals waiting per conversation.** Proposals waiting for the person in one conversation. |
| `apply_records` | 20 | **Records in one proposed apply.** Records one proposal to apply several roster records at once may hold. |
| `message_bytes` | 16 KiB | **Longest message a person writes.** Bytes of one message the person writes. |
| `memory_context_bytes` | 8 KiB | **Memory summaries in her context.** Bytes of her memory's summaries in a new harness's context; the job's context bound applies as well, and she can search for what does not fit. |
| `change_message_chars` | 200 | **Longest shared change message.** Characters of the one-line message of a shared change she proposes. |
| `recap_bytes` | 8 KiB | **Longest recap.** Bytes of the recap a conversation's new harness starts with. |
| `ready_entries` | 100 | **Entries sent when a conversation opens.** Entries the app is sent when it opens a conversation. |
| `ready_bytes` | 512 KiB | **Size of the entries sent then.** Bytes of entries the app is sent when it opens a conversation. |
| `socket_message_bytes` | 64 KiB | **Longest message on the app's socket.** Bytes of one message on the app's socket. |
| `hello_timeout` | 10 | **The app's socket says hello within.** Seconds the app's socket has to say hello. |
| `max_wait` | 25 | **Longest job poll.** Seconds a Station's job poll may be held open, also while `assistant = false`. |
| `sweep_every` | 1 | **Look for jobs nobody took every.** Seconds between an open conversation's looks for jobs no Station took up. |
| `shared_base_wait` | 5 | **A shared change waits for its base.** Seconds a shared change waits for its Station's report of what it was made from. |
| `event_buffer` | 256 | **Events queued for open sockets.** Events queued for one conversation's open sockets; a socket that falls further behind is closed. |
| `route_bytes` | 4 MiB | **Largest route answer to her tools.** Bytes of an AI6 route's answer to one of her tools. |
| `result_chars` | 200,000 | **Longest tool answer she is given.** Characters of one tool's answer she is given; longer is cut. |
| `author_chars` | 200 | **Longest name and email on her commits.** Characters of a person's name and email on her commits. |
| `audit_target_bytes` | 512 | **Longest audit record target.** Bytes of an audit record's target. |
| `proposal_reads` | 16 | **Reads a proposal lists.** Read tool calls of one turn a proposal lists as what she had read. |
| `log_age` | 7,776,000 (90 days) | **Keep her conversation log for.** Seconds an entry of her conversation log is kept; `none` keeps every entry. |
| `log_bytes` | 1 GiB | **Her conversation log, in size.** Bytes of her conversation log kept, every conversation's together; the oldest entries go first, and `none` keeps every entry. |
| `log_prune_every` | 3,600 | **Trim her conversation log every.** Seconds between two passes that drop what her conversation log keeps no longer. |
| `log_flush_timeout` | 10 | **Wait for her conversation log at a stop for.** Seconds a stopping gateway waits for her conversation log to keep what is still queued; `none` waits for all of it. |
| `source_comments` | 10 | **Comments read of a tracker item.** Comments of a tracker item `source_item` reads, the latest. |
| `source_items` | 50 | **Tracker items listed.** Items `source_items` lists. |
| `source_wait` | 30 | **Wait for a live tracker read.** Seconds a live tracker read waits for the Headquarters Station to answer. |
| `source_reads` | 32 | **Live tracker reads waiting.** Live tracker reads waiting for the Headquarters Station at once. |
| `source_answer_bytes` | 1 MiB | **Longest live tracker read answer.** Bytes of the Headquarters Station's answer to one live tracker read. |
<!-- schema:record.assistant.gateway:end -->

`[assistant.pages]`: the pages she publishes and how they are served, read at each use, so a
change applies to the next publish. A quota changed in either direction is a plain change,
never reported, and nothing is evicted when one is lowered. Pages are open by default
(scripts, network, feeds and the frame); each restriction is an option.

<!-- schema:record.assistant.pages:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `max_file_bytes` | 8 MiB | **Largest file of a page.** Bytes of one file of a page. |
| `max_page_bytes` | 16 MiB | **Largest page.** Bytes of one page. |
| `max_page_files` | 200 | **Files in a page.** Files of one page. |
| `max_pages` | 50 | **Pages per person.** Pages one person keeps. |
| `max_person_bytes` | 64 MiB | **All of one person's pages.** Bytes of all one person's pages. |
| `max_total_bytes` | 2 GiB | **All pages on this gateway.** Bytes of all pages on one gateway. |
| `inline_bytes` | 192 KiB | **Largest inline page.** Bytes of an inline page's content. |
| `title_chars` | 120 | **Longest page title.** Characters of a page's title. |
| `max_feeds` | 8 | **Feeds in a dashboard.** Feeds one dashboard declares. |
| `feed_reads_per_minute` | 60 | **Feed reads a minute, per link.** Feed reads one link makes in a minute. |
| `live_refresh` | 30 | **A live report refreshes every.** Seconds between the reads of a live report's feeds, which the app makes while the report is open. Never faster than `feed_reads_per_minute` allows. |
| `staged_uploads` | 64 | **Uploads held from Stations.** Pages Universal Exports keeps staged from Stations at once. |
| `default_ttl` | 86,400 (a day) | **Keep a page for.** Seconds a page lives unless remembered. |
| `open_ttl` | 3,600 | **A view of a page lasts.** Seconds a frame's view token, which the page's files and feeds are named under, is valid. A reload names a new one. |
| `handoff_ttl` | 30 | **A hand-off to a browser lasts.** Seconds a hand-off, the single-use token an app's request gives a browser that holds no page cookie, may wait to be used. A restart ends one not yet used. |
| `handoffs` | 16 | **Unused hand-offs per person.** Hand-offs one person holds unused at once; past it, their oldest ends. |
| `upload_wait` | 30 | **Wait for a Station's files.** Seconds a publish waits for the Station's files. |
| `stage_ttl` | 300 | **Keep an unclaimed upload for.** Seconds a staged upload no call claims is kept. |
| `sweep_every` | 60 | **Sweep expired pages every.** Seconds between sweeps of expired pages, links and staged uploads. |
| `scripts` | `true` | **Run pages' scripts.** Whether a page's scripts run. |
| `network` | `own` | **What a page may reach.** What a page may reach from the browser. |
| `feeds` | `true` | **Dashboards read live feeds.** Whether dashboards may read live feeds. |
| `frame` | `true` | **Show the classification bar.** Whether a page's frame shows the classification bar. The page stays in the gateway's frame either way, which names the view token of its files and feeds. |
| `sharing` | `true` | **People may share pages.** Whether a person may share a page. |
| `max_shares` | 32 | **Subjects a page is shared with.** Subjects one page is shared with. |
| `public` | `true` | **People may make public links.** Whether a person may give a page a public link, which opens it for anyone holding the link, with no sign-in and no feeds. Off, every public link stops answering. |
<!-- schema:record.assistant.pages:end -->

A Station reads `[assistant.limits]` `page_file_bytes` (8 MiB), `page_files` (200) and
`page_bytes` (16 MiB) when it reads a page from her workspace; the gateway's quotas above
decide what is kept.

`[assistant.views]` bounds the views she shows ([Moneypenny](assistant.md#views-she-shows)).

### The directory provider

A directory holds one file per family, named for it: `operations.toml`, `agents.yaml`,
`station.cfg`, and so on, with any of the five extensions. Two files for one family
(`agents.toml` beside `agents.json`) are refused, naming both. `ai6.cfg` in the same directory
is the bootstrap file, which no family is named for. A Station's own records go in
`stations/<id>/`:

```text
config/
  ai6.cfg
  agents.toml
  operations.toml
  theaters.yaml
  station.cfg
  stations/
    hq-1/
      station.toml        # hq-1's own runtime settings over station.cfg
```

The directory is read-only: edit its files by hand or through version control. Its revision
is a digest of the files a Station reads, so a Station notices a change at its next poll.

### The SQL provider

`sqlite:PATH` or a `postgres://` URL keeps each family in a table, `ai6_config_<family>`, with
the columns `scope` (`''` for global, `station:<id>`), `key`, `definition` (a JSON object
with the keys the record has in its file) and `revision`. `[operation.G]` with
`roster = ["007"]` is the row `('', 'G', '{"roster": ["007"]}')`. Every change advances the
`config` row of `ai6_clock` and is checked, in the same transaction, against every view it
touches: the global one and each Station's with records of its own. A tool that writes the
tables directly advances that row in the same transaction, or Stations do not see the change.

### The Registry

The Registry holds what Stations write as they run: check-ins, leases, the Headquarters
term, Runs, Cables, approvals and audit. It stays a store of its own: by default the
provider's database when that is SQL, so one PostgreSQL location configures a whole HA
deployment, else `registry/` in the state directory. Configuration can live in a git
checkout while the Registry lives in PostgreSQL.

## `ai6 config` and `ai6ctl`

The `ai6` command reads its bootstrap and serves; it does not change records. `ai6 config`
keeps only what concerns the bootstrap file:

```console
ai6 config schema                          # every section of ai6.cfg and of the records, with its title
ai6 config schema record.station.scheduler # one section's JSON Schema: titles, defaults, units
ai6 config path                            # the ai6.cfg in use
ai6 config public --output web/ai6.cfg     # the public file a web page reads
ai6 config check                           # what this build cannot read of the stored records
```

`ai6 config check` loads the stored records as a Station starting on this build would and changes
nothing. A SQL roster or Registry is opened without its schema made or moved: one older than this build is reported as `this build would move the schema from N to M`, with how many rows its first start would move, the tables it would drop and each row that would stop it (its table, its key and the reason; the check then fails), and one newer is refused naming both versions; a Registry that does not open fails the check with the reason. In a file Registry it counts the green ink requests and decisions that an earlier build stored in a shape this
one does not read (the Run that asked was kept under `session`), as `green ink records in an earlier
shape: N`, and leaves them as they are: a Station or the gateway rewrites them, in place, as it opens
the Registry (a SQL one rewrites them as it moves its rows, and a row it cannot read stops that start). A green ink
record that does not read even so is listed by its ID, as `unreadable
green ink record ID`, and counts as a record this build would leave out. A record this build cannot read is left out of the start and named, with the reason (the
key or position it fails at, never a value): an Operation, Agent, role, charge, access, theater,
cover, review, compartment, loadout, sandbox, MCP server, overlay, secret, secret provider, pool,
cable, cache or `unex` record, and whatever names a record that is left out. An Agent whose
loadout is left out goes with it, since with no loadout it would run with no sandbox or secrets
policy. A record whose absence would let more through is never left out: the TLS policy, the
access policy, the provider pins, the Station's runtime settings, the Registry's and the roster's
settings, and an `unex` record that sets an `authorizer`, a `sign_in_policy` or a
`proxy_user_header`. The whole configuration is refused instead, and the answer says which record
and why. The command exits non-zero when it names anything or refuses, so a deployment can run
it before it activates a build. It notes, and does not fail for, an Operation with no
[charge](charges.md) of its own, and a `sign_in_policy` that has no rule for `enrol` where passkeys or
one-time codes are configured, since nobody then adds one.

The command also judges that M and every Station have a charge ([Charges](charges.md#configuration)):
it is an error when there is no `m` record, and when the Station checked (`--station`, or the
bootstrap file's `[station] id`) has neither its own `station:<id>` record nor the `station:*`
template. A note says when the Agent of M's charge, or of this Station's, needs a handler that no
provider library found on `[station.plugins] paths` is named for (only a running Station knows its
handlers, so that is a note, never an error), and the same for M's Agent on a Station that holds the
`control` role, which would keep M once it took Headquarters.

Records are managed with `ai6ctl`, through Universal Exports and under the person's actions, as
`kubectl` manages a cluster through its API server. A kind is a family's name (`charge`, `agent`,
`loadout`), or its plural.

```console
ai6ctl api-resources                        # the kinds, the action each needs and which you hold
ai6ctl get agent                            # every Agent, as a document `apply` reads back
ai6ctl get agent 007 -o yaml                # one record; -o cfg (the default), toml, json or yaml
ai6ctl get charge operation:G wake_every     # one field, dotted for a nested table
ai6ctl apply -f ./config/                   # every document of a directory (but ai6.cfg)
ai6ctl apply -f agents.cfg -f charges.yaml  # any documents, each with any kinds' tables
ai6 config public | ai6ctl apply -f -       # standard input, read as a .cfg is
ai6ctl apply --dry-run -f agents.cfg        # check against the stored records; store nothing
ai6ctl apply --replace -f agents.cfg        # store records that leave out fields the stored ones hold
ai6ctl history agent 007                   # the last definitions the store kept, newest first
ai6ctl restore agent 007 --revision 41      # store one of them again (an ordinary apply, audited)
ai6ctl set charge operation:G max_turns_per_hour=4   # fields of the stored record, values by their type
ai6ctl unset charge operation:G max_turns_per_hour   # back to the default
ai6ctl edit agent 007                       # the record in $EDITOR, stored on save
ai6ctl delete agent 007                     # refused while another record names it
ai6ctl apply --station hq-1 -f hq-1.cfg     # a Station's own records (--station on every verb)
```

An apply stores each record whole, as the document gives it, so a document that leaves out a field the stored record holds would drop it. The answer (and `--dry-run`) lists, for each changed record, the fields it `removes` and `changes`, and for an Operation the Sources and Sleepers it loses and the open standing Missions those Sleepers feed. An apply that removes a field is refused, naming the fields, unless `--replace` is given (for the named `KIND/KEY` records, or for every record of the documents when it names none): add the missing fields to the document, or replace on purpose. Adding and changing fields needs nothing new. `ai6ctl get` writes each record with the revision it was read at (`_revision`); `apply` sends it back, and stores nothing of the apply, answering 409 with the revision now stored, when a record is no longer at it.

The store keeps the last `[text] roster_history` (default 10) definitions of each record, with the revision, time and person that stored them: `ai6ctl history KIND KEY` lists them and `ai6ctl restore KIND KEY --revision R` stores one again as an ordinary apply that replaces the record. A kept definition shows a credential as `<redacted>`: in the `unex` and pool records as a read of them does, and in every other family a text is hidden when its schema marks it `x-sensitive` or when it is shaped like a credential (a host's token, a private key, a signed token). Where the family's schema declares no such field (an environment, a provider's own settings) the name decides: a text is hidden when the last word of its name is `password`, `secret`, `token`, `credential`, `authorization`, `api_key`, `session` or the like, so `GITHUB_TOKEN` is and `context_tokens`, `token_budget` and `password_file` are not. A number, a switch and a reference (`{ provider, key }`) are always shown. A field the live record names a secret (`secret_fields`) is hidden in the versions kept before it was named, and when a gateway starts, the versions already kept are shown again the same way. A secret that was once written in a record as a literal may still have been read, so it is to be rotated, not only removed. Restoring a version keeps the credential the stored record holds, under the rule for any write: a version whose provider settings differ from the stored ones in more than numbers and durations (a port counts) is refused where it would keep that credential ([reading a credential back](access.md)), so type the credential into the document and apply it instead. One that would store the text `<redacted>` in a field is refused, naming the field. Only a SQL configuration provider keeps history; the files provider takes no edits through the gateway.

A document is read by extension (`.cfg` and `.toml` are TOML, `.json`, `.yaml`, `.yml`), a `.cfg`
may name another format on its first line (`#!yaml`), and `--format` overrides both. Its top-level
tables name the kinds: `[agent.007]`, `[charge."operation:G"]`, a singleton's `[assistant]`, the
plugins' `[[library]]` entries. A document named for a whole-record family's file (`access.toml`,
`station.json`) that has no table of that family's name is the record itself.

`apply` is all or none: every document is read first, the gateway checks the whole configuration
the records would leave and stores them in one transaction, and a refusal names why. It needs the
manage action of each kind named, audits each record it stores, and prints the revision it moved
to. A record that lets more through than what is in force (today the `assistant` record) is held until the
request is repeated with `--yes`. `set`, `unset`, `edit` and `delete` read the record first and
write it back against the revision they read, so an edit made meanwhile is refused; `--if-revision`
names one instead. `delete` is refused while another record names the one it removes, listing
them and where in each the name is; `--force` removes it anyway and the audit record says what
still named it.

- A word counts as naming a record when it is a whole string or table key equal to its name
  (`handler`, `provider`, `model` and `effort` name something else), so a field that only happens
  to hold the same text is listed too, and a person judges. A secret, often named like a setting
  (`path`, `token`), is named only where a record takes a secret's name: a `secrets` list (a
  loadout's, a route's), a `secret` value (a pool account's), and a pool account of its name that
  reads a secret and names none. The provider's own checks still apply: the removal is refused
  if the configuration it leaves is not acceptable, such as an Agent another `extends`.
- Each store, removal and refusal is an audit record, `roster.update`, `roster.remove` or
  `roster.refused`, on the kind's resource; an Operation write that raises or lifts a subtree
  cap, drops a lock, raises a locked value or removes a capped or locking Operation adds one
  `roster.bounds_changed`.
- A directory of files takes no changes: edit its files, or move the configuration to SQL.

A first install starts every service on an empty database. The bootstrap's `chief` is the first
person, holding every action, and loads the rest: `ai6ctl apply -f ./config/` with that
person's token.

## Who can write the provider

Whoever writes the provider decides which provider libraries every Station loads (`plugin`;
each host still applies its own `[station.plugins] profile`; changing it through the gateway takes
`plugin.manage` on `config:plugin` as well as `config.manage`, by the record routes and by `apply`,
global or a Station's own), its TLS policy (`tls`), the programs a
Station starts on its own host (a `theater` runner), the files a Station reads secrets from
(`secret`), and who signs in to Universal Exports and what they may do (`unex`, `access`).
Treat the provider's write credentials as sensitive as the strongest role they grant. Every
report those records cause is logged at start and sent at check-in.
