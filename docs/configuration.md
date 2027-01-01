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

The rest of the settings are on their own pages: [Policies](policies.md#policies-the-policies-record),
[Configuration providers](configuration-providers.md#configuration-providers), [Records and limits](records.md) and
[Clients](clients.md).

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
same shape everywhere AI6 takes one: a [secret provider](credentials.md#secret-providers), the secret's
`key` there and whatever further fields that provider declares, flat beside them.

```toml
password = { provider = "file", key = "db-password" }     # a file; one trailing newline is dropped
password = { provider = "env", key = "AI6_DB_PASSWORD" }  # an environment variable
password = { provider = "inline", value = "the value" }   # inline
```

`file`, `env` and `inline` are built in, and they are the only providers this file can name: it is
read before any provider library loads, and before the configuration provider that holds
`[secret.<name>]` and `[secret_provider.<name>]` records. A relative `file` key is relative to this
file. `inline` is for this file and a host's other files: a setting of a record takes none
([A credential typed into a provider's settings](access.md#a-credential-typed-into-a-providers-settings)).

A file is the strongest form. A variable is inherited by every process the reader starts, and an
inline value is copied and committed with the file, so both are outside the shipped `default` policy
(its `bootstrap` rules): `ai6 config check` lists them, and so does the Station's check-in, as findings
of its `settings`, as it does a limit above its default ([Limits](records.md#limits-the-registry-record)). They are allowed. A secret's value never appears in a message, a log or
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

[oo.appearance]                       # Outer Office: on the Clients page
look = "office"
mode = "system"
```

A Station publishes when the file has both `[unex] url` and `station_token`; a `url` alone is for
`ai6ctl`, Outer Office and the link the Station's node keeps to the gateway, which proves itself by
its own key. The Station's `[unex] station_token` and the gateway's are one value, so a host running
both names it once.

With no `station_token`, a gateway whose `listen` is loopback makes one: a file `station-token` in its
state directory, with no access but its owner's (32 random bytes as 64 hex digits, never
printed). A Station of the same user on the same host, with no `station_token` of its own, reads that file
and publishes to `[unex] url`, else to `http://<listen>`; one that finds the file open to other users
does not read it. On that first start the gateway also takes `http://<listen>` as its public origin when
`public_origin` is unset, makes the link and page keys it would otherwise stop for, and signs the
host's own accounts in (`coqui_access_system`, which on Linux needs a
[PAM service](access.md#the-hosts-own-accounts)) with the account that runs it as chief, when the `unex`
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
([Moneypenny's limits](records.md#moneypennys-limits)).

`universal-exports` takes `--config`, `--provider`, `--registry`, `--listen`,
`--public-origin`, `--plugin-path` and `--plugin-profile` over the file.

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

`[unex]` says where Universal Exports is and how the gateway runs. A client reads the
first few keys; the rest are the gateway's.

<!-- schema:unex:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `url` | none | **Universal Exports' origin.** Universal Exports' origin, where a Station publishes and `ai6ctl` and Outer Office connect. Unset, a Station publishes nothing and `ai6ctl` tries its loopback default. |
| `ca_file` | the public roots alone | **More certificate authorities to trust.** A PEM file of certificate authorities its clients trust for Universal Exports besides the public roots. |
| `client_cert` | see meaning | **Operator CLI client certificate.** The operator CLI's client certificate selection: auto, none, a thumbprint or subject query. The private key stays in the operating system's keystore. Default: auto, a sole certificate whose issuer the server asks for. |
| `negotiate` | `auto` | **Sign in with the computer's ticket.** When Outer Office signs in by itself with the Kerberos ticket the person's computer holds, where the gateway takes one: `auto` tries once when the sign-in page opens, `after_success` only where the page's button has worked before, `off` never, and shows no button. |
| `spn` | see meaning | **Universal Exports' Kerberos service.** The Kerberos service `ai6ctl --negotiate` and Outer Office on Windows ask a ticket for, `HTTP/NAME`. A browser chooses its own. Default: `HTTP/` and the host of `url` as it is written, no DNS alias followed. |
| `station_token` | see meaning | **Station channel credential.** The credential of the Station channel: a Station publishes with it, and Universal Exports accepts it. `ai6ctl` never reads it. Default: none. A gateway that listens on loopback then makes one in its state directory, for its owner alone, and a Station of the same user on the host reads it from there; a Station elsewhere publishes nothing, and a gateway beyond loopback refuses to start. |
| `listen` | 127.0.0.1:7082 | **Gateway listener.** The loopback address it listens on, behind the HTTPS reverse proxy. |
| `public_origin` | see meaning | **Public origin.** The public HTTPS origin browsers reach it at. Default: `http://` and the listener's address on loopback; `universal-exports` beyond loopback refuses to start without it. |
| `proxy_secret` | see meaning | **Reverse-proxy secret.** What a trusted reverse proxy sends in `X-AI6-Proxy-Secret`, when it asserts who is signed in. Default: none, and no reverse-proxy identity is accepted. |
| `proxy_secret_min_bytes` | 32 | **Shortest reverse-proxy secret.** The fewest bytes the reverse-proxy secret may hold; a smaller value accepts a shorter secret. |
| `factor_key` | see meaning | **One-time code sealing key.** The key every gateway sharing a Registry seals one-time code secrets with, so the database holds none in the clear. Default: none, and no one-time code factor can be set up or checked. Changing it invalidates every enrolled factor. |
| `factor_key_min_bytes` | 32 | **Shortest one-time code sealing key.** The fewest bytes `factor_key` may hold; a shorter key seals nothing, so no factor can be set up, and a lower floor accepts a shorter key. |
| `state_dir` | see meaning | **Gateway state directory.** Where it keeps its state: verified copies of provider libraries, and the Registry when nothing else names one. Default: the platform's state directory. |
| `agent_link_identity` | see meaning | **The gateway's key for agent links.** The key the gateway proves itself with to the relays of people's own agents (Noise, the PEM text of a PKCS#8 key), a reference to the secret that holds it. Gateways that serve the agent link behind one address must share it, or each relay must pin the gateway it dials. Default: the `file` provider's `moneypenny/agent-link-identity` in the gateway's state directory. Beyond loopback, a key neither named here nor present there stops the start, and so does a named one its provider does not hold, until `universal-exports config make-keys` makes it; a gateway on loopback with no `station_token` makes it, for its owner alone. |
| `relay_key` | see meaning | **The gateway's key for mail between gateways.** The key file every gateway sharing a Registry seals what it mails with, so the database holds no bearer or secret of a person in the clear. Made the first time, readable by its owner alone; gateways behind one address must share it, or a gateway cannot open what another sealed. Default: `relay-key` in the gateway's state directory. |
| `browser_link_identity` | see meaning | **The gateway's key for browser links.** The Noise key used on browser links (the PEM text of a PKCS#8 key), a reference to the secret that holds it. Replicas behind one origin share this key. Default: the `file` provider's `browser-link-identity` in the gateway's state directory. Beyond loopback, a key neither named here nor present there stops the start, and so does a named one its provider does not hold, until `universal-exports config make-keys` makes it; a gateway on loopback with no `station_token` makes it, for its owner alone. |
| `pages_key` | see meaning | **The key for page cookies and view tokens.** The key that signs page cookies and view tokens (32 random bytes, written as base64), a reference to the secret that holds it. Gateways serving one set of pages share it. Default: the 32 bytes of the file `.key` in the pages directory. Beyond loopback, a key neither named here nor present there stops the start, and so does a named one its provider does not hold, until `universal-exports config make-keys` makes it; a gateway on loopback with no `station_token` makes it, for its owner alone. |
| `webtransport` | `false` | **Offer WebTransport to browsers.** Offer WebTransport for browser links. Default: false, with links on WebSocket. Requires the gateway's TLS certificate and UDP forwarding from the public HTTPS origin. |
| `webtransport_listen` | see meaning | **WebTransport listener.** UDP address for WebTransport. Default: the gateway listener's address and port. |
<!-- schema:unex:end -->

`[station.plugins]`, and `[unex.plugins]` for the gateway, say which provider libraries are
loaded.

<!-- schema:station.plugins:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `paths` | none | **Where to look for providers.** Directories or library files to scan for providers. Default, when none is set: the directory of the running program and `../lib/ai6` beside it, each only where it exists. A set list replaces that default. |
| `profile` | see meaning | **How libraries are checked.** How a library is checked. Default: `strict` with a pin set, `report` without. |
<!-- schema:station.plugins:end -->

`[unex.access]` names who is always chief:

<!-- schema:unex.access:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `chief` | none | **Always chief.** Subjects (`account:<name>`, `person:<id>`, `group:<name>`) that are always chief, whatever the access policy says: host access is already the trust root. None of them can be removed through the API. |
<!-- schema:unex.access:end -->

`[unex.pages]` says where Moneypenny's pages are kept and served:

<!-- schema:unex.pages:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `dir` | see meaning | **Pages directory.** Where pages are kept. Default: `pages` in the gateway's state directory. |
| `origin` | see meaning | **The pages' own origin.** The pages' own origin, such as `https://pages.example.net`, served by a second listener that holds only page routes. Default: none, so pages share the API's origin by design, and nothing is logged about it. |
| `listen` | 127.0.0.1:7083 | **The pages' own listener.** The loopback address of that second listener. |
<!-- schema:unex.pages:end -->

`[unex.tls]` makes the gateway serve TLS itself:

<!-- schema:unex.tls:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `certificate` | none | **The gateway's certificate.** A PEM file of the gateway's certificate and its chain. The gateway serves plain HTTP for a reverse proxy, and with `key` both are needed. |
| `key` | none | **The certificate's key.** A PEM file of the certificate's private key. |
<!-- schema:unex.tls:end -->

`[unex.link]` adds a second way in for Stations' links:

<!-- schema:unex.link:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `webtransport` | see meaning | **Station links over WebTransport.** The UDP address the gateway also listens on for Station links over WebTransport. Needs `[unex.tls]`, and UDP forwarding from the public origin's host to this address's port. Default: none, no UDP port is opened, and Stations dial the WebSocket. |
<!-- schema:unex.link:end -->

`[station]` is what a Station and the `ai6` command need first:

<!-- schema:station:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `id` | see meaning | **Station ID.** The Station's ID in the shared Registry. Default: the one kept in the state directory, made up on first start. |
| `state_dir` | see meaning | **State directory.** Where the Station keeps its state. Default: the platform's state directory. |
| `listen` | 127.0.0.1:7081 | **Listener.** The Station's private listener. |
<!-- schema:station:end -->

`[station.identity]` says where the Station's identity is kept:

<!-- schema:station.identity:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `dir` | the state directory | **Identity directory.** The directory holding `identity.pem` and `peers/`. |
<!-- schema:station.identity:end -->

`[station.secrets]` says where secret files are read:

<!-- schema:station.secrets:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `dir` | see meaning | **Secrets directory.** The directory a relative secret file is read from. Default: `secrets` beside the bootstrap file, else in the user's configuration directory. |
<!-- schema:station.secrets:end -->

`[station.peers]` is where other Stations reach this one:

<!-- schema:station.peers:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `listen` | none | **Listener for other Stations.** Where this Station listens for other Stations, over TLS on one port: `ai6-station/1` for those it has accepted, and the pairing exchange for those that are joining. |
<!-- schema:station.peers:end -->

`[station.node]` is what this host's Bohío node takes from its own file and never from the
Registry:

<!-- schema:station.node:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `headquarters` | none | **Headquarters Stations.** The Stations this node accepts as Headquarters: when any is named, a Station is Headquarters here only when it is named, its certificate marks it Headquarters-eligible and it holds the lease. The owner chooses it for each host. Default: none named, so `headquarters_any` decides. |
| `headquarters_any` | `true` | **Any eligible Station is Headquarters.** With no Station named in `headquarters`: whether every Station whose certificate a pinned root marked Headquarters-eligible (`ai6 secret-trust certify-station --headquarters`) and that holds the lease is Headquarters here. A writer of the Registry cannot make a Station eligible, so it cannot make itself Headquarters. Off, no Station is Headquarters here unless named. Default: yes. |
| `in_process` | `true` | **Serve the node in the Station.** Whether `ai6 serve` serves this host's node on its own threads when no `ai6 theater serve` holds the node lock. Default: yes, so a Station has a node: it makes a node key, keeps a link to Universal Exports and publishes its node record (no listening port unless `[node] listen` names one). Off, a Station serves no node until `ai6 theater serve` runs on the host. |
<!-- schema:station.node:end -->

### Opening at start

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
request is repeated with `--yes`. So is one that approves a place where a secret is sent
([Access](access.md)): `--yes` answers the lines the command prints, and when others stand there by
then it stores nothing and says to run it again. `set`, `unset`, `edit` and `delete` read the record first and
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
  `roster.bounds_changed`, and a save that approves where a secret is sent adds one `roster.approve`
  that names the places.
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

## On other pages

- <a id="limits-the-registry-record"></a>[Limits: the registry record](records.md#limits-the-registry-record)
- <a id="policies-the-policies-record"></a>[Policies: the policies record](policies.md#policies-the-policies-record)
- <a id="the-prompt-cache-the-cache-record"></a>[The prompt cache: the cache record](records.md#the-prompt-cache-the-cache-record)
- <a id="importing-what-an-ai6cfg-set"></a>[Importing what an ai6.cfg set](records.md#importing-what-an-ai6cfg-set)
- <a id="ai6ctl"></a>[ai6ctl](clients.md#ai6ctl)
- <a id="outer-office-unex-and-oo"></a>[Outer Office: [unex] and [oo]](clients.md#outer-office-unex-and-oo)
- <a id="agent-handler-settings"></a>[Agent handler settings](records.md#agent-handler-settings)
- <a id="providers-a-record-can-choose"></a>[Providers a record can choose](records.md#providers-a-record-can-choose)
- <a id="configuration-providers"></a>[Configuration providers](configuration-providers.md#configuration-providers)
- <a id="families"></a>[Families](configuration-providers.md#families)
- <a id="what-stays-restart-only"></a>[What stays restart-only](configuration-providers.md#what-stays-restart-only)
- <a id="single-sign-on"></a>[Single sign-on](records.md#single-sign-on)
- <a id="universal-exports-limits"></a>[Universal Exports limits](records.md#universal-exports-limits)
- <a id="the-gateways-keys"></a>[The gateway's keys](records.md#the-gateways-keys)
- <a id="station-runtime-limits"></a>[Station runtime limits](records.md#station-runtime-limits)
- <a id="moneypennys-limits"></a>[Moneypenny's limits](records.md#moneypennys-limits)
- <a id="the-directory-provider"></a>[The directory provider](configuration-providers.md#the-directory-provider)
- <a id="the-sql-provider"></a>[The SQL provider](configuration-providers.md#the-sql-provider)
- <a id="the-registry"></a>[The Registry](configuration-providers.md#the-registry)
