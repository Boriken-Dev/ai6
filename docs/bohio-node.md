# The Station's Bohío node

Every Station's host serves a [Bohío](https://github.com/Boriken-Dev/bohio) node: the way in for
other Stations (a Theater on this host), for Headquarters (M can read a dark Station's logs and
repair it) and for people. The node is the Bohío library linked into `ai6`; its settings, its key
and its grants are AI6's own, and it reads no Bohío configuration file.

```toml
# the station record
[node]
listen = []                        # the default: no port of the node's own; ["tcp://ADDRESS:PORT"] opens one more
dial = ["gateway"]                 # the default: Universal Exports, or the ID of a Station whose node listens
refresh = 30                       # seconds between reads of the grants in the Registry
```

The `[node]` table is documented with the other `station` tables in
[configuration](records.md#station-runtime-limits). The node reads it when it starts and keeps the last good copy
in `<state>/node/settings.json`, so it starts when the configuration provider is dark; a change
applies at its restart.

## Serving

`ai6 theater serve` runs the node as a process of its own, as the Station's account. It holds
`node.lock` in the state directory for as long as it runs, so it outlives the Station: a Station
that is down or crash-looping can still be reached. `ai6 theater serve id` prints the node's id
(`sha256:` and 64 hex digits), which a client pins.

`ai6 serve` serves the node on its own threads by default, unless a running `ai6 theater serve`
holds the lock (that process takes precedence) or the host's own bootstrap file turns it off with
`[station.node] in_process = false`. The Station says `serving the Bohío node in-process; it
stops with the Station`, makes the node key and publishes its node record, and its check-in carries
`node.hosting = "in-process"`: a node that does not outlive its Station. With `in_process = false` and
no `ai6 theater serve`, a Station serves no node, makes no node key and publishes no node record.

**The node has no port of its own.** A Bohío link is accepted on the ports the Station already
listens on, told apart by the connection's first byte, read inside the listener's handshake wait
(`[node] first_byte_wait`, 10 seconds; on the peers port `[peers] handshake_timeout`):

| First byte | Is | What happens |
| --- | --- | --- |
| `0x00` | a Bohío socket | the node of this process serves it (`[station.node] in_process`, the default); otherwise it is closed and logged at most once a minute |
| `0x16` | TLS | on the peers port, the Station TLS and pairing handshake as before; on the API port, the HTTP server as before |
| an ASCII letter | HTTP | on the API port, the HTTP server as before; on the peers port, closed |
| any other, or none in time | | closed |

Each connection waits for its first byte on its own, so a silent one holds up no other. The API port
keeps at most `[node] first_byte_waiting` (256) silent connections; past it, the one that has waited
longest is closed. An HTTP client that opens a connection before it needs it (a pre-connected
socket) finds it closed after the wait and opens another; a kept-alive connection that has sent a
request is not held to it.

The node's `max_connections`, `max_unproven_per_source` and `max_links_per_peer` count these links
like any other. A node of a separate `ai6 theater serve` cannot take a socket another process
accepted, so such a socket is closed (the logged line says so); that node is reached over the link
it keeps to Universal Exports. The API port is loopback in every deployment: a Bohío client on
another host reaches the node through the peers port (`[station.peers] listen`) or through the
gateway.

**What an existing `listen` does.** A Station whose record lists `[node] listen` still starts, and
the node still binds each listed endpoint beside the shared ports: nothing is removed, and no
default listens (the former default `tcp://0.0.0.0:17630` is gone). Delete the entries once clients
connect through the Station's ports; until then the port stays open, and a firewall rule for it
stays needed.

**The defaults open no port.** `listen` is empty and `dial` is `["gateway"]`: the node keeps a link to
Universal Exports and is reached over it, so no firewall changes and nothing listens for the node.
Another Station reaches a node by an endpoint in its record when it publishes one, else by a link its
own node holds to it, else through the gateway.

## A node reached through Universal Exports

A node whose `dial` lists `gateway` dials the gateway at `[unex] url` (with `ca_file`), else the one on
its own host, by the transports the Station's own link uses, and proves `node.key`. It needs no
`station_token`, so the node of a Station that does not publish keeps the link too. The gateway takes the
link when the node record that Station signed names the key and the roots the gateway pins
(`AI6_EXPORTS_SECRET_TRUST`) vouch for the record; it asks again every `[unex.gateway]
station_recheck` and ends the link when the record names another key, or when the Registry could not be
read for `station_link_staleness`. The link does not depend on the Station's: with the node as a
process of its own (`ai6 theater serve`) it is up while the Station is stopped, and M or a person can
still read that host's status and repair it. It is dialled again with the waits of `[publisher]`.

A Station asks for a node on its own link and names the Station; so may a person, on a link signed in
as them, who holds `station.host` on that Station. The gateway joins the two streams and carries what
passes. The Bohío proof and all that follows run from the asker to the node, so:

- the gateway decides who may ask, and ends a person's stream when they lose `station.host`;
- the node decides by its own keys and grants what the asker may do, as on every other way in. A
  Station's repair key, a Station's node key and a person's enrolled key are what they are there;
- the gateway carries sealed records. It keeps none of them and cannot read a command or its output.

Each stream is audited as `station.host.relayed` (the asker as actor, `station:<id>` as resource)
before it is joined, with `join=<id> state=opened`, and once more when it ends, with the bytes that went
each way and which side ended it. One that cannot be recorded is not joined. `[unex.gateway]`
`node_links` bounds the nodes linked at once, `node_joins` the streams carried at once and
`node_joins_per_opener` those of one asker; past a bound the stream is refused with the reason.

`ai6 theater serve` says at start whether its node keeps a link: `linked to Universal Exports`,
`dialling Universal Exports`, or `no link to Universal Exports` and why. Without `[unex] url` and with
no gateway on its host a node has no gateway to dial: it keeps no link, says so in the log, and is
reached on the Station's ports, on an endpoint in `listen`, or by naming in `dial` a Station whose node
listens.

The link is dialled at `/v1/links/node`, which a reverse proxy must pass on as a WebSocket
([access](access.md#behind-a-reverse-proxy)). With several gateways a stream is joined at the one the
node is linked at; a Station linked at another is told that the node has no link there.

The node has two keys of its own in the state directory, Noise identities made at first start with
no access but its owner's (mode 0600, or on Windows an access list of its own). `node.key` is the
node's: what other Stations pin, and what a Theater on another Station's host dials with, so
that work is `station:<this Station>` and nothing more. `repair.key` is the key this Station's
repairs of other Stations' hosts dial with (M's tools and a person's repair route, which go through
`HostService`): it is `headquarters` on the other node, and only while this Station holds the lease.
Neither is the Station's certificate. The Station binds them in the Registry:
`station_nodes/<station>` holds the node's id, the repair key's id, the endpoints, account, version,
the `ai6` the node runs (`<install_dir>/node/bin/ai6`) and the bootstrap file it runs with.

**What the Registry is believed for.** The Registry is a place to keep documents, not a root of trust:
whoever can write it (a Station's own login, a build script that read it) can write any document, so
a node believes a document only when its signature holds against the roots *that node's Station
pins* (`trust.json` in its sealing directory, the roots `ai6 secret-trust` makes, with the
revocations the Station already reads), the same roots a gateway checks a Station's proof against.
`station_nodes/<station>` is signed by that Station, with the key its Station certificate names
(`ai6 secret-trust certify-station`); the grants (`node_grants`, and their tombstones), the people's
answers (`node_people`) and the enrolled keys (`bohio_keys`) are signed by the gateway, with a key a
root certified for `host-grants` (`AI6_EXPORTS_SECRET_REQUESTER`, certified with `ai6 secret-trust
certify --purpose host-grants`); the proof that a key completed a handshake is signed by the Station
whose node saw it. A document that is unsigned, signed by the wrong kind of signer, kept under a
key other than the one it names, signed further ahead of the node's clock than `[node] clock_skew`
allows (300 seconds by default: the difference two machines' clocks may have, so one far-future
signature cannot hold a document's place against every later one), signed under a certificate older
than one the node already saw for the same signer, or older than a copy of the same document the
node already saw is ignored and named in the node's log, and one that cannot be read leaves the
others standing. A Station with no root pinned believes no document of the Registry: only the
grants made on the host answer. A gateway with no such key writes no grant, answer or key.

**What a node keeps so a replay fails after a restart.** The newest signing time the node saw of
each document and the highest certificate serial it saw of each signer (a Station's or the
gateway's) are kept in `<state>/node/floors.json` (private), apart from the copy of the grants, so a
restart, a lost or aged copy of the grants or a fresh process keeps them: an older copy of a
document, and a certificate renewed at a higher serial without revoking the old one, are refused
from then on. A newer serial seen in one read retires the older ones in that same read. Renewing a
certificate is still `certify` at the next serial; `revoke` of the old serial is what ends it on a
node that never saw the new one. **A node with no floor on disk** (a new install, or the file lost)
takes its first read of the Registry as the baseline: it believes only documents not older than
what that read shows, and it says so in its log at start. It cannot tell an older copy that someone
put back before that first read, so install a node while the Registry is read by its owner alone, or
read the Registry's documents once from a node that already holds floors.

**Which Station is Headquarters is this host's decision, and by default a root's.** The lease is not
signed, and a writer of the Registry can write the row that names any Station; what a writer cannot
write is a certificate a pinned root signed. So a Station is Headquarters on a node only when all
hold: the node's file chooses it, its signed record's certificate marks it Headquarters-eligible
(`ai6 secret-trust certify-station --headquarters`, signed by a root this node pins) and it holds the
lease. By default the file chooses every Station: `[station.node] headquarters` is empty and
`[station.node] headquarters_any` is `true`, so the Station M runs on is Headquarters on every node
with no list to keep. **The threat this answers:** someone who can write the Registry (a Station's
own login, a build script that read it) writing the lease row, or a node record claiming to be
eligible, to make their Station Headquarters: neither makes one, because eligibility is the root's
signature and a record or lease row without it gives nothing. What a writer can still do is move the
lease among Stations a root already certified. A host that wants fewer chooses it: naming Stations
in `headquarters` limits Headquarters on that host to them, and `headquarters_any = false` with none
named gives no Station the Headquarters grant on it. To take eligibility away from a Station (for
example one whose account an Agent's Mission can read), certify it again without `--headquarters`
and revoke the old serial. A node that only dials (`listen = []`) publishes no
endpoint, and Headquarters reaches it through the link it keeps to the gateway.

## Who may connect

Every connection and every stream is decided from AI6's grants, and refused when they cannot be
read and no copy was kept.

A grant is a signed Registry document (`node_grants`): the node (`station:<id>`, or `*` for every Station),
the subject (`headquarters`, which is the Station that holds the Headquarters lease now and so
follows M wherever it runs; `station:<id>`; `person:<id>`), Bohío's permission names (`info`,
`fs.read`, `fs.write`, `exec`, `shell`, `session`, `forward.connect`, `forward.listen`, `power`,
...), the directories file operations are confined to, the programs `exec` and `shell` may start,
the rules `forward.connect` may reach and `forward.listen` may bind (`HOST:PORT`, a CIDR network or `unix:PATH`
as Bohío writes them; a permission with no rule allows nothing), an expiry and who made it. A name Bohío does not know is refused where the grant is written. A peer
holds the union of the live grants that name its subjects on this node. Headquarters' key is the
repair key in the signed record of the lease holder, so a Station that took the lease over is let
in and the one that lost it is not. A Station's node key is only `station:<id>`: a Theater that
`access = { station = "a" }` places on the lease holder is not Headquarters there.

The node reads the Registry again every `[node] refresh` seconds and Bohío asks it at every proof,
every stream's open and every `[link] recheck`, so a grant taken away ends a running stream within
a refresh and a re-check. The last good copy is kept in `<state>/node/grants.json` (private): a
dark Registry answers from it, and a node that starts dark starts from it, for `[node] cache_life`
seconds (a day by default) after it was read; past that only the grants made on the host answer,
so a grant taken away while the node was dark ends then at the latest. With neither, nothing the
Registry grants is allowed. The lease's end is judged at each question, not when it was read.

Each node gives Headquarters, as its own, the default grant: `info`, `fs.read`, `fs.write`, `exec`,
`shell` and `session`, with file operations confined to the Station's log directory
(`<state>/logs`), the staging directory for incoming releases (`<install_dir>/incoming`) and what
`[node] file_roots` adds. A `file_roots` entry that is, holds or lies in the state directory, the
identity directory, the directory of the bootstrap file or `<install_dir>/{releases,current,node}`,
or that is not an absolute path without `..`, is left out and named in the node's log at start. It is never in the Registry, so nothing written there adds to it, and
`[node] headquarters_grant = false` takes it away. The Station that holds the lease and is eligible holds it
(unless the host's file narrows that, above). **Never grant file operations on the Station's
state directory, its identity or configuration directory or the installed releases**: `node.key`,
`repair.key`, `identity.pem` and the Registry login are there, and whoever reads them is the Station
on every node, whoever writes `node/local-grants.json` holds any permission with no record. The
`facts.grant.reaches` finding reports `exec` and `shell` as running as the node's account.

Each node also accepts every Station whose signed node record names its key, with no permission, as
its own and likewise never in the Registry: it is what lets the link a Station dials in, and every
stream over that link is judged by that Station's own grants, so it runs nothing, reads nothing and
is not told what the host offers. A Station that places a Theater on this host (`access = { station = ...
}`) still needs the grant of [Theaters on another Station's host](#theaters-on-another-stations-host);
the gateway makes it when the Theater is configured, below.

On the host, `ai6 theater grant PEER --allow info,exec [--fs-root DIR].. [--program NAME].. [--forward-connect RULE].. [--forward-listen RULE].. [--expires 2h]`
adds a grant that needs no Registry (the way in for bootstrap and for a Station whose Registry is
out of reach), `ai6 theater grants` lists them with the Registry's, and
`ai6 theater serve revoke PEER` takes the host's grants to a peer away. They are in
`<state>/node/local-grants.json`, read at every question, and merged with the Registry's (a file that
cannot be read is reported and leaves the Registry's grants in force). The node tells the Registry
of every grant the host's files ever held, by what it says (`station.host.grant.local`: the peer,
what it allowed, the directories, programs and forwards, when it ends, and the operating-system user
who ran `ai6 theater grant`), including one that ended or was taken away before the node next read
the Registry; it remembers what it told by content in `local-grants.told`, and a flag in the file
that says it is audited changes nothing. `ai6 theater grant` is the one way these files change, on
the host.

## People, and what the gateway adds

A person reaches a Station's host with a Bohío client, a key their own client holds. Two actions
at `station:<id>` govern it, both held by the chief and seeded in no other role
([access](access.md)): `station.host.grant` makes and takes away grants to that Station's node
(on every Station, for a grant to every node), and `station.host` is what a person must also hold
there, at every question, for a grant to them to count.

```console
# a person enrols the key their client prints (their own sign-in; an API key may not)
POST /v1/user/me/bohio-keys                      {"id": "sha256:…", "label": "laptop"}
GET  /v1/user/me/bohio-keys                      # pending or proven
DELETE /v1/user/me/bohio-keys/{key}

# a person with station.host.grant on the Station
GET    /v1/user/stations/{id}/host/grants
POST   /v1/user/stations/{id}/host/grants        {"subject": "person:ana", "allow": ["info", "fs.read"],
                                                  "fs_roots": ["/srv/shared"], "forward_listen": ["127.0.0.1:0"],
                                                  "expires_in": 7200}
DELETE /v1/user/stations/{id}/host/grants/{grant}
```

A key stays pending until a node sees it complete a handshake (`[unex.gateway] bohio_key_proof_wait`,
600 seconds): that proves its holder has the private key. One key belongs to one person; another
person enrolling it is refused, so is a key that is a Station's node or repair key, and a person may
hold `[unex.gateway] host_keys_per_person` keys. A node proves a key at its next refresh with its
Station's signature, and audits it (`station.host.key.proved`).

The gateway asks, every `[unex.gateway] host_recheck` seconds, whether each person who enrolled a
key and holds a grant to a node holds `station.host` on that Station, and keeps each answer in the
Registry for `host_answer_life` seconds (`node_people`). A node accepts a person's key only while a
standing answer says yes: a person who lost `station.host`, a person the directory no longer knows
and a gateway that stopped asking are each refused at the node's next question. The same holds when the Registry is dark: the kept copy answers for the Stations and Headquarters, but a person's answer lapses after `host_answer_life`, so the people lose the way in until a gateway asks again.

A grant of `exec`, `shell`, `session`, `forward.connect`, `forward.listen` or `power` is a fact the
policy in force judges (`facts.grant.reaches`): the shipped `default` reports it with the answer
(`findings` in the `201`), a profile a person chose may refuse it by rule (`403`, naming the policy,
the layer and the rule), and `open` asks nothing. Every route is audited before it acts
(`station.host.grant`, `station.host.revoke`, `station.host.key.enrol`, `station.host.key.remove`),
and one that cannot be audited does nothing.

## What is audited

Every event the node reports is an audit record `station.host.<event>` (`link_up`, `link_down`,
`opened`, `refused`, `revoked`, `paired`, `pairing_refused`, `stranger`, `forwarded`, `power`,
`media`, `vscode`). The actor is the peer's subject (`station:<id>`, `headquarters:<id>`,
`person:<id>`, else `unknown:sha256:…`), the resource and the first word of the target
`station:<id>`, followed by what Bohío says of the event (the protocol, the target of a forward).
Bohío's events carry no command or path, so what a person runs with their own client is audited
per stream; what AI6 itself starts over a node (M's tools, the gateway's repair routes, a Theater's
commands) is audited with its command, `station.host.act`, before it runs, and does not run when its
record cannot be written. The record ends with the command, as a JSON array (so `["a b"]` and
`["a","b"]` differ), up to `[node] command_audit_bytes` and to what is left of the 512 bytes the
Registry keeps of a record's target; a longer command is cut there (`truncated=true`). Before it stand
the SHA-256 of all of the command (`argv_sha256`), the working directory, the names of the variables it
sets (never their values), whether its input is a pipe and, for what a charge's harness asks, the
decision and its reason. Every record's
ID names its Station and has a random part, so two nodes' records never collide. Files and forwards
a Theater opens on another host are audited by that node's own per-stream `opened` and `forwarded`
records, not one record per file or forward by this Station.

Keys that prove themselves and are refused are counted, not recorded one by one: the first from a
source in a `[node] stranger_window` is a record, and the window's end files one record with the
count and a few of the keys; the queue holds `[node] audit_queue` records and counts what it had no
room for (`station.host.audit_queue_dropped`). While the Registry cannot be written the records wait
in `<state>/node/audit-spool.jsonl` (private) and go out first, in order, once it can. Past
`[node] spool_max` bytes the oldest go and one `station.host.audit_dropped` record counts them: the
records of refused keys first, then links, and an act, an opened stream or a grant last. The dialing
and the forwards a node keeps up are logged, not audited.

## Theaters on another Station's host

```toml
[theater.build-host]
access = { station = "worker" }
```

A Theater whose `access` names a Station is that Station's host, reached through the node it serves
and no other way in. This Station reads `station_nodes/worker` in the Registry (a record that the
roots this Station pins do not vouch for is ignored), dials its first endpoint pinned to the node id
the record names, and proves itself with its own node key, so the other node's grants to
`station:<this Station>` are what it holds there, and never what Headquarters holds, even on the
Station that holds the lease. The Theater's programs, files and terminals are the node's: it needs `info`,
`fs.read`, `fs.write`, `exec` and `shell` (file operations stay inside the grant's `fs_roots`), and a reverse
`forward` (what an `egress` of `"station"` needs) is offered only when the grant also holds `forward.listen`, which the
probe asks the node for; the grant's `forward_listen` rules say what it may bind, and a bind none allows is refused. The host's own Theater `local` never goes through a node.

A Station that is to place work on another's host publishes its node record (it does when its node
runs, in its own process or as `ai6 theater serve`), because the other node accepts a Station by that
record. When the other node does not grant it, the Theater is unreachable with the node's words and
the grant to make:

```console
$ ai6 theater grant sha256:… --allow info,fs.read,fs.write,exec,shell    # on the other Station's host
```

or a grant to `station:<this Station>` through the gateway.

**The gateway makes that grant when the Theater is configured.** Storing a `theater` record whose
`access` names a Station's host (`PUT /v1/user/roster/theaters/{key}`) writes, for each Station that
manages the Theater (the one it is scoped to, or every other Station in the Registry for a Theater of
all of them), a grant on the host's node to `station:<that Station>`, signed with the gateway's
`host-grants` key like any grant it makes. It holds the permissions of `[unex.gateway] theater_grant`
(`info`, `fs.read`, `fs.write`, `exec` and `shell` by default) with file operations in
`theater_grant_roots` (`/`). The person who stores the record must hold `station.host.grant` on the
host's Station, and the policy in force judges the grant's permissions as it does a grant a person
makes (`facts.grant.reaches`), refusing the write when a rule refuses; both are checked before
anything is stored, by `POST /v1/user/resources/apply` too (a dry run included), for each Station's host
the Theater reaches: the one it names, and those of the Theaters its link goes `through`.

**A Theater names a Station's host in one way,** `access = { station = "<id>" }`. A `node` whose
`server` is the node or the repair key of a Station, this one included, is not opened: the Theater is
unreachable, and its reason names the Station and the form to use. The gateway asks for the same right
and the same judgement of such a record before it stores it. When the node records in the Registry
cannot be read, neither the gateway nor the Station takes the node for nobody's: the record is not
stored, or the Theater not opened, with the reason.

Each grant is audited first (`station.host.grant`, naming the Theater), and
storing the record again changes nothing. Removing the Theater, or storing it again with another
host or none, takes the grants it made away (`station.host.revoke`). The answer's `changes` lists
what was granted and taken away, or why a grant could not be written (the gateway holds no key to
sign host documents, say), which leaves the record stored. A record written in a file, or
stored through `POST /v1/user/resources/apply`, makes no grant: make it as above. The grant that lets
Headquarters dial a Station that only dials (`forward.connect` on Headquarters's node) is still made
with `ai6 theater grant` or through the gateway; Bohío has no rule for a held link to name. A Station whose node publishes no
endpoint dials out (`[node] dial`) and is reached
[through Universal Exports](#a-node-reached-through-universal-exports), which works wherever either
node runs, or over a link it holds to this Station's own node, which works while this Station serves
its node itself (`ai6 serve`, not a separate `ai6 theater serve`). A Theater of it, and a repair by
Headquarters, says why each way failed when neither is there. Each command and each terminal started
on the host is audited first as `station.host.act` (actor `station:<this Station>`, the command in
the target) and is not started when its record cannot be written; the node's own events on the
other side are that Station's audit. File operations are audited per stream by the node, not one
record per file.

`ai6 config check` notes an ssh Theater whose `host` is a host a verified `station_nodes` endpoint
names, since `access = { station = "<id>" }` reaches the same host through the node, with the grants
and the audit AI6 keeps.

## Git between Stations

A node lends the other Stations of the fleet, the ones whose signed node record names their key, the
permission `git` (Bohío's git over a link) and nothing else
with it: read on the checkout (`path`) of each Operation of the roster whose `stations` let that
Station have it, and read and write on the folder `shared/` of its state directory, where the bare
repositories it keeps for `checkpoint_remote = "station:ID"` are made by the first push. A path
outside those folders is refused by the node. The asking Station opens the stream itself over the
link it holds and hands it to one Git through a pipe made for that call; it serves no Bohío control
endpoint, and no program of Bohío's is installed. What each address does is in
[Operations](operations.md#sharing-a-projects-source-between-stations). Git runs as the account of
each node: a checkout that belongs to another account is refused by `safe.directory`, and the
reason says so.

## Repair from the host

`ai6 theater repair` is the way in that works on a Station that is dead. Each verb prints one JSON
object (`"verb"`, then its report) and exits non-zero when it did not do what it was asked; a failure
prints `{"ok": false, "error": {"kind": …}}` with `kind` `unsupported` (naming the setting),
`refused` or `failed`.

| Verb | What it does |
| --- | --- |
| `status` | Whether the Station's unit runs, its newest check-in within `[node] health_wait`, the release `current` and `node` name, the installed releases |
| `logs [--lines N] [--unit station\|node] [--since SECONDS] [--contains TEXT]` | The newest lines of the Station's log or its node's (`journalctl -u <unit>`; on Windows `station.log` and `node.log` in `%LOCALAPPDATA%\AI6\logs`): those of the last `SECONDS` that hold `TEXT`, looked for in the newest `[node] log_search` lines |
| `config-check` | The current release's `ai6 config check`, of the bootstrap file this command was given |
| `restart` | Restarts `[node] station_unit` |
| `manifest --manifest FILE` | Reads a manifest and prints the release, its SHA-256 and every file with its own: what an approver is shown; changes nothing |
| `install RELEASE --manifest FILE [--manifest-sha256 HEX]` | Installs a release delivered to `incoming/RELEASE` |
| `rollback [RELEASE]` | Returns to the named release, else the one before the current |

`install` and `rollback` need `[node] install_dir`; without it they answer `unsupported`, naming
`[node] install_dir`. The directory holds one install:

```text
<install_dir>/releases/<id>/{bin,lib}   a release, read-only once installed
<install_dir>/incoming/<id>/{bin,lib}   files arriving for a release: the one directory a grant writes here
<install_dir>/manifests/<id>.json       the manifest each release was installed under
<install_dir>/current                   the release the Station runs (a link; a junction on Windows)
<install_dir>/node                      the last release that passed the health wait; the node runs it
<install_dir>/history.json              the order `current` moved in, and each release's manifest hash
```

A release's files are put in `incoming/<id>/` first (over the node, with Bohío's file operations,
under the default grant's staging root) and described by a manifest, a version 1 JSON file:

```json
{"version": 1, "release": "r2", "files": [{"path": "bin/ai6", "sha256": "…", "executable": true},
                                          {"path": "lib/station/plugin.so", "sha256": "…"}]}
```

`install` refuses, with nothing changed, a manifest for another release, a path outside `bin/` and
`lib/` or with a `..`, a delivered directory that is itself a link, a file the manifest does not list,
a listed file that is missing, a link, and any file whose SHA-256 differs. `--manifest-sha256` is the
digest a decision approved: a manifest that hashes to anything else is refused. It does not trust a
directory a grant could still be writing: the delivered directory is moved to a staging directory no
grant reaches, each file is opened without following a link and read once while it is hashed and
copied into the release, and the copy is what runs, read-only. Only then is `current` switched (a link
made beside it and renamed over it, so a reader sees one release or the other), the Station's unit
restarted and the Station waited for: its unit running as a process that is not the one that was
running, and `[node] health_stable` check-ins in a row after the restart, within `[node] health_wait`.
A release that does not get there is taken back (`current` returns, the unit restarts,
`rolled_back` is true and `ok` false) and `node` never moved. `rollback` goes only to a release an
install made: it hashes the release again against the manifest recorded then and refuses one that
was never installed or has changed. A release that does
moves `node`, then the oldest releases past `[node] releases_keep` are removed (never the ones
`current` and `node` name), and the node restarts its own unit once its answer is out, to run the
new release. A first install has no earlier release to go back to, and the report says so.

The Station restarts through the host's service manager: `systemctl restart <unit>` or, on Windows,
`schtasks /End` then `/Run`. A Station whose check-ins cannot be read (the Registry is down) is never
called healthy.

On Linux the node's account may usually not restart a system unit. Either a polkit rule lets it restart
exactly the Station's and the node's units, or `[node] restart_request` names a file the node makes in
place of asking the service manager. The file is empty and nothing reads it: that it is there is the
request. Two units of the administrator's take it, and a folder only the node's account can write holds it
(a `tmpfiles.d` line, `d /run/ai6-node 0700 ai6 ai6 -`):

```ini
# ai6-station-restart.path
[Path]
PathExists=/run/ai6-node/restart-station
Unit=ai6-station-restart.service

[Install]
WantedBy=multi-user.target

# ai6-station-restart.service
[Unit]
StartLimitIntervalSec=10min
StartLimitBurst=10

[Service]
Type=oneshot
ExecStart=/usr/bin/rm -f -- /run/ai6-node/restart-station
ExecStart=/usr/bin/systemctl restart ai6-station.service
```

`restart`, `install` and `rollback` then wait `[node] restart_request_wait` (100 seconds) in all for the
file to be taken and the unit to run as a new process, and fail otherwise; a request nobody took is
removed again. Past its limit the path unit stops watching until `systemctl reset-failed` for both units
and `systemctl start ai6-station-restart.path`. The node restarts itself, after an install, by ending its
own process, so its unit needs `Restart=always`. If the Station runs under the same account as the node,
keep the folder out of what the Station's unit may write (`ProtectSystem=strict`).

## Repairing a Station's host from Headquarters

M, Headquarters's charge, and people with `station.host` on a Station reach that Station's host
through its node to read its status and log, run a command, and run the verbs of `ai6 theater
repair`. Every act runs on the target's host over its node (a [Theater on another Station's
host](#theaters-on-another-stations-host)), started by the Headquarters Station: the gateway holds no
node key and never reaches the target. The target's node grants Headquarters what the act needs
(`exec`, with `info` and the file permissions), through the repair key: the Station's node key is
only the Station. The repairs run the target node's own `ai6` (`<install_dir>/node/bin/ai6`, which its
record names, with `--config` and the bootstrap file it runs with), not whichever the host's `PATH` finds.

| Who | How |
| --- | --- |
| M | `station_heal` (status, log, restart and, failing that, rollback, with a Report), `station_host_status`, `station_logs`, `station_check`, `station_host_exec`, `station_host_read`, `station_host_write`, `station_host_list`, `station_host_terminal`, `station_repair` (restart, config-check, rollback, install) and `station_add` (a Station on a [new host](chief-of-station.md#adding-a-station)), in M's charge only; a Station's charge has `station_logs` and `station_check` for its own Station and none of the others, an Operation's charge none ([M on every Station and Theater](provider-libraries.md#m-on-every-station-and-theater)) |
| A person | `POST /v1/user/stations/{id}/host/status`, `/logs` and `/repair`, relayed to the active Headquarters Station as pairing is; `ai6ctl stations host ID status\|logs\|repair VERB\|requests\|decide REQUEST`; the Host tab of the Station's page in Outer Office |
| Moneypenny | Nothing: she has no host tool, and none of these routes is offered to her; nothing runs in the background |

Every act is written to the audit log before it runs (`station.host.act`, the asker as actor, the
target as `station:<id>`, the command in the record) and does not run when the record cannot be
written. M's acts are audited as `charge:m`, a person's as `person:<id>`.

**The repair profile decides each verb.** The profile in force judges the verb as two facts (`facts`
section): `repair.unattended` lists the verbs that run without a person, and `repair.permitted` lists
the verbs the profile allows at all. The `default` profile ships with `status`, `logs`,
`config-check`, `restart`, `exec`, the file verbs (`read`, `write`, `list`), `terminal`, `install` and `rollback`
unattended (AI6 works and heals by default, each act audited first), and `power` and `account` held
for a person (they are verbs a profile may name; nothing in AI6 runs them yet). `exec` runs any
command as the node's account, which includes `ai6 theater repair install` and the change of a
release link: a profile that takes `exec` unattended takes install and rollback with it, whatever it
says of those verbs; a person who wants a decision for them chooses a profile that holds `exec`. A verb outside `repair.permitted` is refused,
naming the profile, its layer and the rule. Each rule is data a person edits like any other: a profile
may hold `restart` for a decision, refuse `exec`, or take everything (`open` does).

**A verb that waits** files a request (record family `repair_requests`: the Station, the verb, the
SHA-256 of the arguments, who asked, why, and later who decided). The answer to the asker says the
request waits (`202` through the gateway). An install's request carries what the install changes, read
from the host when the request is filed: the manifest's release, its SHA-256 and every file with its
own (`summary`), and nothing is filed when the manifest on the host is not the one named. A person
with `approval.decide` **and** `station.host` on `station:<id>` decides it, and not their own request
(`POST /v1/user/stations/{id}/host/requests/{request}/decide`, `ai6ctl stations host ID decide
REQUEST --approve|--deny`, or the Host tab), and the decision is audited first. M is woken `repair_decided:<request>`;
asking again with the request's ID and the same arguments runs the act once. A decision covers
exactly the Station, the verb and arguments it was made for, each length-prefixed in the digest (an install names its manifest's SHA-256, which
`ai6 theater repair install --manifest-sha256` checks again on the host), is used once, and a request
nobody decided or took lapses after `[node] repair_request_life` (24 hours by default).

Through the gateway, `[unex.gateway] host_act_wait` bounds how long a person's request waits for
Headquarters's answer and `host_acts_waiting` how many wait at once.

Where the gateway still accepts the shared Station token (`AI6_EXPORTS_SHARED_STATION_TOKEN=on`, the
posture before Stations were certified), any Station that holds it can take Headquarters's queue of
people's requests and answer them, which uses up a person's approval. Certify the Stations
(`ai6 secret-trust certify-station`) and leave the token off, so each such request is proven by
a Station's own certificate.
