# Identity, pairing and the gateway link

How a Station proves who it is, how two Stations pair, and the link between a Station and
Universal Exports.

## Station identity

Stations do not connect to each other: they coordinate through the Registry, and each publishes to
Universal Exports. With the `station-tls` feature a Station still has an identity of its own, a
persistent certificate kept in `identity.pem` in its state directory, with the peers it trusts under
`peers/`, and beside it the [sealing key](credentials.md#logins-kept-in-the-registry) logins are sealed to, published
in the Registry and signed by this identity. `ai6 identity` prints its fingerprint (`sha256:` and 64 hex digits), `ai6 peer waiting` lists
what is waiting in that store, and `ai6 peer accept FINGERPRINT` pins one; any spelling of a
fingerprint is read, grouped base32 included.

Every file of the Station that holds a private key (`identity.pem`, `identity.next.pem`, `sealing.key`, `sealing.sign` and `gateway-link-identity`) is made readable by its owner alone: mode `0600` given when the file is made on Unix, and on Windows an access list of its own, not inherited from the directory, that allows the account the Station runs as and nobody else (a group that the directory names, such as the one a Codex sandbox runs as, gets nothing). At start the Station takes the access off a private file in its state and identity directories that has more, as an earlier release or a restored backup can leave it, and prints one line, `ai6: info: made these private files readable by their owner alone: ...`, naming them. A file it cannot restrict is reported at check-in, as a notice in the Station's `settings`, and the Station goes on.

`ai6::station::identity` also holds the mutual TLS configurations for a link between Stations, the
`ai6-station/1` protocol, on the shared [coqui-peer-tls](https://boriken-dev.github.io/coqui-peer-tls/)
crate. What a handshake accepts is set by the [`tls` record](configuration-providers.md#configuration-providers); by
default that is the crate's intermediate preset (TLS 1.2 and 1.3, SHA-2 pins). A Station listens for other
Stations only when `[station.peers] listen` (or `ai6 serve --peer-listen ADDRESS`) names an address;
see the next section for how two Stations come to accept each other.

## Pairing Stations

Two Stations meet without anyone copying a fingerprint. Both pin each other's certificate in their
`peers/` store; pairing is how that happens. One port serves two ALPN protocols: `ai6-station/1`, strict (a
peer whose certificate this Station has not accepted is refused at the handshake and left waiting, as
`ai6 peer waiting` lists it), and `coqui-pair/1`, which takes a certificate nobody trusts yet, carries only
the pairing exchange, and ends with each side accepting the other's certificate. An unknown key that offers
`ai6-station/1` is still refused. The listener answers a connection that completed `ai6-station/1` with the
protocol's name, then takes and gives one successor-certificate announcement
(see [Rotating a Station's certificate](#rotating-a-stations-certificate)) and closes: the point is that both
ends pinned each other.

Three ways in, each switchable live in the `station` record's `[peers]` table (edited through
Universal Exports; `ai6 serve` restarts its peer listener loop itself when modes, lifetimes,
`pin_attempts` or `max_connections` change, and applies `handshake_timeout` on the next
connection):

| Mode | How | Default |
| --- | --- | --- |
| Invitation | `ai6 peer invite` makes a one-use link (`--uses N`, `--valid-for 24h`, `--label L`, `--address HOST:PORT`) and prints `ai6-join:sha256:ID/SECRET@HOST:PORT`. The joiner runs `ai6 peer join LINK`. The joiner pins the inviter's id first and sends the secret only to that certificate, so a wrong address leaks nothing. | on |
| Device flow | `ai6 peer join ai6-join:sha256:ID@HOST:PORT` (a link with no secret) prints a code and waits. The operator at the other Station runs `ai6 peer pending CODE` (the joiner's id, address and label, which is its own word and proves nothing), then `ai6 peer approve CODE` or `deny CODE`. | on |
| PIN | `ai6 peer pin` at the listening Station shows a PIN; the joiner runs `ai6 peer join --pin PIN ADDRESS`. | off |

`ai6 peer ping ID ADDRESS` connects over `ai6-station/1`, pinned by id, and prints what the Station says, to
check that both ends accepted each other. `invite` needs no running Station (the invitations are files in the
store); `pin`, `pending`, `approve` and `deny` call the running Station's `/internal/pairing` routes with its
API token, so they run on its host.

Beyond the host, operators enroll and pair peers through Universal Exports (`/v1/user/stations/pairing/*`,
each audited and gated by `station.enroll` on `station:<id>`). Universal Exports relays requests to the
named Station or the active Headquarters Station. The relay requires a Station proof unless the gateway
operator explicitly allows the shared Station token (`AI6_EXPORTS_SHARED_STATION_TOKEN=on`), which is
reported.

- **CLI (`ai6ctl`):** `ai6ctl stations pair [--station ID]` with `invite [--uses N] [--valid-for D] [--label L] [--address HOST:PORT]`, `pin [--clear]`, `pending [CODE]`, `submit [--slot N]` (reads the PIN from stdin or a hidden prompt, never from argv), `approve CODE --peer-id PEER_ID` and `deny CODE`.
- **Outer Office:** each Station's **Pairing** tab (`#/stations?station_id=ID&tab=pairing`, visible to people with `station.enroll`) shows the listener state, non-secret status, waiting PIN slots, and the `[peers]` settings that are outside the policy in force (the `peers.*` findings, also in the Station's `settings` on `/v1/stations`, and shown as risk status where they widen credential reach), lets the operator mint invitations (automatically cleared on Refresh and at expiry), show/withdraw/submit PINs (cleared on Refresh and at expiry), and look up a device-flow code to see its peer ID, address and claimed label (marked unverified) before approving (bound to the inspected peer ID) or denying.
- **Moneypenny:** reads pairing status through the gateway and can propose withdrawing a PIN with operator confirmation. Both require `station.enroll`. Invitations, PINs and device-flow codes are credentials handled directly by operators.

| Key | Where | Default | |
| --- | --- | --- | --- |
| `listen` | `[station.peers]` (`ai6.cfg`) | none | Where it listens for Stations. With none it listens nowhere. |
| `invitation`, `device` | `[peers]` (`station` record) | true | Turn a mode off to refuse it (stricter). |
| `pin` | `[peers]` (`station` record) | false | **Reported at start and on change:** a short secret, with `pin_attempts` as its only guard. Enables both Station-shown PINs and submitting a joiner-shown PIN (`submit`). |
| `pin_ttl`, `device_ttl` | `[peers]` (`station` record) | 600 | Seconds a PIN or a device code lasts; `none` never expires, reported. |
| `pin_attempts` | `[peers]` (`station` record) | 1 | Tries a shown PIN allows; more is reported. A wrong PIN spends the try, so the right one then finds none. |
| `invitation_uses` | `[peers]` (`station` record) | 1 | Maximum uses an operator-minted invitation may allow; more is reported. |
| `invitation_ttl` | `[peers]` (`station` record) | 86400 | Maximum lifetime in seconds (24 hours) for an operator-minted invitation; more is reported. |
| `max_connections` | `[peers]` (`station` record) | 256 | Connections served at once; more are closed unanswered. |
| `handshake_timeout` | `[peers]` (`station` record) | 10 | Seconds to finish the TLS handshake. |

| `rotate_margin` | `[peers]` (`station` record) | 2592000 | Seconds before its certificate ends that this Station makes a successor and announces it (30 days). |
| `rotate_check` | `[peers]` (`station` record) | 3600 | Seconds between the Station's looks at whether its certificate is due and its peers have the successor. |
| `retire_after` | `[peers]` (`station` record) | 604800 | Seconds a peer's old certificate stays accepted here after its successor is promoted (7 days); more is reported, `0` ends it at once. |
| `require_approval` | `[peers]` (`station` record) | false | A peer's successor waits for an operator here (`promote_successor` in the trust store) instead of being promoted by the first handshake that proves it. |
| `switch_without_peers` | `[peers]` (`station` record) | false | A peer this Station has no address for and that has not connected holds the switch until it does. `true` switches anyway and that peer refuses this Station until an operator pairs it again; **this is reported**. |

Not yet available: `ai6 serve --join`. A device-flow joiner cannot be listed, only found by the code it shows: the pairing library keeps no list of them.

## Rotating a Station's certificate

A certificate ends, and a key can leak, so a Station replaces its certificate without becoming a new Station.
Nobody runs a command: the Station looks every `rotate_check` seconds, and when its certificate ends within
`rotate_margin` it makes a successor (a new key, kept in `identity.next.pem` beside `identity.pem`).

1. It announces the successor to each Station that accepted it, over an `ai6-station/1` connection the *current*
   certificate authenticated. Only that key can name its successor: the peer's trust store records the
   announcement against the certificate the connection proved, so a Station it never accepted, an accepted one
   claiming another's successor, and a certificate nobody announced are all refused. The announcement goes in
   either direction of a connection: a Station also hands its successor to a peer that dials it.
2. It connects to the peer again presenting the successor. The peer's handshake proves the successor holds
   its key and promotes it: the successor is accepted and the old certificate is accepted only for
   `retire_after` seconds more. With `require_approval` the peer records the proof and refuses until its
   operator promotes the successor.
3. When every peer that accepted it has the successor, it switches: the successor becomes `identity.pem` in
   one rename and the listener presents it from the next connection. A peer it has no address for (one that
   joined it, so it never dialed) is handed the successor when it next connects, and promotes it when this Station
   presents it. A Station learns where a peer listens from `ai6 peer join` and `ai6 peer ping`.

A peer that is itself rotating is followed the same way: a Station that dials it by the certificate it accepted
accepts the successor the peer announced and promoted, and records where it now answers.

Replaying an old announcement does nothing: once a successor is promoted the old certificate is retiring, and a
retiring certificate cannot announce another. After the retire window the old certificate is refused at the
handshake. The trust store's rotation events (a successor announced, a successor promoted) and this Station's own
(`station.identity.successor.made`, `station.identity.switched`) are written to the Registry's audit log as
`station.peer.successor.announced`, `station.peer.successor.promoted`, `station.identity.successor.made` and
`station.identity.switched`.

The sealing key keeps working across a switch. Before it switches, a Station has its old identity sign a
link to the new one (kept in `identity.succession`) and re-publishes its sealing key signed by the new
identity with those links. A secret grant or `ai6ctl secret grant --trust STATION=FINGERPRINT` that names the old
fingerprint still holds: the check accepts a key signed by the pinned identity or by one it vouched for through
an unbroken chain of links, and refuses a key signed by any other identity. Sixteen links are kept.

The gateway does not pin `identity.pem` (it knows a Station by the certificate a root signed,
[below](#how-a-station-proves-itself-to-universal-exports); that certificate is renewed on its own).

## How a Station proves itself to Universal Exports

Every request a Station makes under `/v1/station/` is authenticated in one place at the gateway, before
any route runs. A Station that holds a [certificate](credentials.md#logins-kept-in-the-registry) proves itself with
it: the request carries an `ai6-station-proof` header, the Station's certificate (the one `ai6 secret-trust
certify-station` makes, signed by a root the gateway pins) and a signature of the request's method, path and
query, the time and a random nonce with the key the certificate names. The gateway checks the certificate
against `AI6_EXPORTS_SECRET_TRUST` (its pinned roots, its clock skew and the revocations it has read), the
signature, and that the nonce is new, and the route then knows which Station asked. A proof is used
once for the whole site: gateways that share a Registry and the same `[unex] relay_key` also take its
nonce in the Registry (`station-proof/<name>`, sealed, named by an HMAC of the Station, serial and
nonce, kept until twice the clock skew after the proof's own time), so a proof one gateway accepted is
refused (`401`) at every other, and a Registry that cannot keep the nonce (or does not answer within
`[unex.relay] registry_wait`) answers `503` rather than believe a proof that may have been used. A
process that can write the Registry's factor rows and deletes these documents lets a captured proof
be used at another gateway until it ends; it cannot forge one. A `station` the request
names, in its query or its body, that is not the certificate's own is refused with `403` on every route that
carries one (controls, the assistant desk, attach, pages). The certificate is the one a Station already holds
for its sealing, so there is no second credential to make, rotate or revoke: `ai6 secret-trust revoke`
stops a Station here as it stops it there, within `revocation_refresh` (5 seconds by default).

A certified Station registers Runs in its own name and takes typed input for its own Runs. It can
publish lifecycle updates, terminal output and event frames, and issue attach grants
only for Runs registered in its name. It cannot mint or revoke a person's bearer
(`/v1/station/access-tokens` answers it `403`): only the shared Station token can. Replicas read the same registration from the Registry, so the
Station can publish at any gateway that shares it. A link enrolled with a certificate uses the same
registration checks for lifecycle updates and terminal output. An HTTP request for another Station's
Run gets `403` with the route and the reason. The response leaves the owner's identity private.

Only the shared
token can write a Run registered without a Station. Only the certified Station holding the
live Headquarters lease can take or answer a source read. The shared token works as described below.

A Station proves itself this way when its `sealing.trust` pins a root and it has a certificate that holds. A
Station that has no certificate that holds sends the shared `[unex] station_token` after all, and says so
once on standard error; a gateway that pins a root refuses it. A Station never sends both.

**The shared token.** The `station_token` names no Station: any holder can poll, report and answer for any
other. `AI6_EXPORTS_SHARED_STATION_TOKEN` on the gateway sets whether it is still accepted:

| Value | Meaning |
| --- | --- |
| `auto` (default) | Accepted while the gateway pins no root (`AI6_EXPORTS_SECRET_TRUST` names none), since no certificate could be believed; refused as soon as one root is pinned. |
| `on` | Accepted always. The gateway reports that it accepts the shared token. |
| `off` | Refused always. |

While the token is accepted the gateway says so on standard error at start and `/v1/stations` lists it among the
gateway's degradations (`station-credentials`). `AI6_EXPORTS_STATION_PROOF_NONCES` (100000 by default) is how many
proof nonces the gateway keeps, each for twice its clock skew; a proof is refused when they are all in use.

**Moving a Station off the shared token.** A Station that proves itself and one that sends the token can use
one gateway together, so a deployment moves one Station at a time:

1. Upgrade the gateway first: an older one does not read proofs, so a Station that proves itself is refused by it.
   A gateway that already pins a root refuses the token under `auto` as soon as it is upgraded, so put
   `AI6_EXPORTS_SHARED_STATION_TOKEN=on` in its environment before the upgrade. The gateway reports the
   setting at start-up and in `/v1/stations`. Stations that have not moved keep working.
2. Make each Station prove itself: pin the root in its `sealing.trust` and certify it (`ai6 secret-trust pin` and
   `certify-station`, see [Secrets](credentials.md#logins-kept-in-the-registry)), then upgrade and restart it. It sends
   proofs from its first request; with no certificate that holds it sends the token and says so on its standard
   error (`cannot prove itself`).
3. When every Station has moved, restart the gateway with `AI6_EXPORTS_SHARED_STATION_TOKEN=on` and watch its
   standard error: it prints `a Station request used the shared Station token` at the first use after it
   starts, so no such line after a few minutes of polling means no Station uses the token any more.
4. Set `AI6_EXPORTS_SHARED_STATION_TOKEN=off`, or remove the setting (`auto` refuses the token while a root is pinned).
   A Station's `[unex] station_token` is then never sent while its certificate holds; the gateway still needs its own
   copy to start.

TLS protects the request body in transit. A gateway behind a reverse proxy that ends TLS should be
reached from the proxy over a network no one else is on.

### Renew a Station certificate without interrupting it

This procedure is certificate **renewal** with the Station's **same existing keys** (`sealing.key` and
`sealing.sign`) for expiry — for example, the deployed Stations' serial-1 certificates, which expire on
**2027-02-26**. Renew each Station early enough to allow seven days of overlap, one Station at a time.

> **Compromised key:** This renewal procedure does **not** rotate keys. If a Station's sealing or
> signing key is compromised, it needs new keys (revoke the affected serial first, then provision new
> keys; key replacement is not covered by `rotate-station` yet).

1. Upgrade Universal Exports first. It must provide the Station-proof-only
   `GET /v1/station/credential` route, which verifies the candidate and audits a Station and serial
   not already recorded (`station.certificate.verified`).
2. On the Station host, run `ai6 secret-trust station-keys --config STATION_CONFIG`. Carry the
   Station ID and both printed **public** keys to the certifying host over a trusted channel.
3. On the certifying host, sign a replacement using those same public keys, with a higher serial and
   an overlapping validity period (or a new validity period if renewing an already expired
   certificate). Include `--headquarters` if the current certificate has that purpose. This example
   renews serial 1.

   ```sh
   ai6 secret-trust certify-station --issuer ROOT_KEY --station STATION_ID \
     --sealing-key SEALING_PUBLIC_KEY --signing-key SIGNING_PUBLIC_KEY \
     --serial 2 --days 90 --out replacement.cert
   ```

   Keep the root key on the certifying host. Carry `replacement.cert` back to the Station. Use a
   staging path outside the Station's active `sealing.cert` and leave `--publish` off at issuance.
4. Activate the staged certificate on the Station.

   ```sh
   ai6 secret-trust rotate-station --config STATION_CONFIG --certificate replacement.cert
   ```

   The command checks the signed replacement against the Station's pinned root, local keys and
   current certificate (even if the current certificate has already expired, the candidate is still
   verified against the pinned root). It refuses a replacement whose `not_after` is earlier than the
   current certificate's unless `--force` is passed. After verifying the candidate with Universal
   Exports, it writes a `station.certificate.activate.intent` audit record (aborting on failure),
   updates the shared Registry using compare-and-swap on the read revision, keeps the replaced
   certificate as the previous copy (`sealing.cert.prev` locally and `cert.prev` in the Registry)
   until that old serial is revoked (the Station falls back to it only if the current certificate is
   unusable), installs the replacement as `sealing.cert`, and records `station.certificate.activated`.
   Running Station publishers pick up the new serial within 30 seconds. The shared Station token can
   remain disabled throughout. A refusal from the gateway leaves the current certificate active. If
   publication succeeds and the local write fails, rerun with the same replacement file.
5. Confirm that the command reported the new serial. Check the Station and its traffic in Universal
   Exports. In a deployment with multiple gateways, verify that every instance pins the issuer and
   accepts the successor. Keep both serials valid during the overlap (normally seven days for a
   planned expiry renewal; wait until all active Stations/gateways have adopted the new serial and
   in-flight requests using the old serial have finished) so requests still carrying the old
   certificate succeed. Only **after** the replacement serial is verified and active everywhere,
   publish the previous serial's revocation from the root host:

   ```sh
   ai6 secret-trust revoke --config REGISTRY_CONFIG --root ROOT_KEY \
     --subject station:STATION_ID --serial 1 --publish
   ```

   `revoke --publish` writes a `station.certificate.revoke.intent` audit before publishing and
   `station.certificate.revoked` after (removing any kept `sealing.cert.prev` / `cert.prev` copy of
   that serial). It refuses to revoke the serial the Station currently uses unless `--force` is
   passed. Gateways refresh the root-signed revocation within the configured refresh interval (5
   seconds by default). Peer TLS uses the separately pinned `identity.pem`.

## When Universal Exports goes away

A Station publishes each Run's states and terminal output to Universal Exports. A gateway that
stops answering costs the Run nothing: the harness runs on, and the Station tries again with
growing pauses (`[publisher] publish_retry_delay`, `retry_max_delay`). Its `/internal/publisher`
reports it unhealthy, with the reason, until an event gets through.

Universal Exports holds its Runs in memory, so one that comes back has forgotten them. When it
answers, and every `refresh_every` seconds in case it restarted during a quiet spell, the Station
registers each live Run again with its Mission's brief and sends its latest state, and its
sequence goes on from where it was, so a viewer's cursor stays good. Operator controls and terminal
input resume by themselves, since each is a poll the Station keeps making.

What is lost while it is away:

- **Terminal output past the queue.** `[publisher] queue` frames wait, of up to `terminal_bytes`
  each, across the Station's Runs; past that the oldest go. The Station counts them
  (`lost_terminal_bytes` in `/internal/publisher`), and the Run's sequence skips a number there.
- **States in between.** When the queue is full, a Run's newer state replaces its older one, so
  the gateway's timeline can skip a state the Run passed through. Its latest state always
  arrives.
- **Whatever the gateway held, if it restarted**: every Run's scrollback, and any Run that
  ended before the gateway came back and has no state still waiting. The Registry keeps the
  Missions themselves.
- **Input typed into a gateway that went away**, and controls it had queued and not handed over,
  since it holds them in memory too.

The Run itself loses nothing: its harness and its record of the work are on the Station.

A viewer is told when output is missing: a sequence that skips a number, or a position older than
what the gateway holds, [reaches its terminal as a notice](terminals.md#a-viewer-reconnects-from-what-it-has).
A state skipped in the timeline is not announced.

## The link to Universal Exports

A Station holds one link to Universal Exports. Over it the Station publishes its Runs and the
gateway gives it the operators' controls and the terminal input people type at its Runs, in place of
the requests and the long polls those use over HTTP. `[publisher] gateway_link` chooses:

| Value | The Station |
| --- | --- |
| `auto` (default) | tries the link and publishes over HTTP while it is down; why it is down shows only in `link.error` of `/internal/publisher` |
| `on` | insists on it: when it cannot hold one it says why on standard error (once for each reason), in `link.error` of `/internal/publisher` and, once the link has been down longer than `link_proof_wait` plus `link_heartbeat` times `link_heartbeat_misses` or a dial has failed, in its check-in as a `gateway-link` degradation (a fault the operator asked to hear of, not a setting), and publishes over HTTP meanwhile, so nothing waits on it |
| `off` | never dials: every request is HTTP |

The setting is read from the `station` record as it stands, so a change applies to the next link
without a restart. `link_proof_wait`, `link_heartbeat` and `link_heartbeat_misses` bound how long a
link has to prove itself and how long a quiet gateway is waited for.

**What proves the link.** Before it dials, the Station enrols the key of its link with the gateway
over HTTP (`POST /v1/station/link`), proved as every request under `/v1/station/` is, by its
certificate or, while the gateway accepts it, the shared token: a certified Station can enrol only
itself. The key is the Station's own Noise key, made the first time in `gateway-link-identity` in its
state directory; the Station's TLS identity is an X.509 key, which a link cannot prove. The gateway
answers with its own link key, which the Station pins: the proof, not the TLS certificate, says who
answers. The link then proves both keys and the Station names itself in the first message sealed on
it. The gateway serves the link only when the key that proved it is the one enrolled for the Station
it names; any other key, a key enrolled for another Station, and a Station that enrolled another key
since, are refused (`a link was refused` on standard error).

**Where the enrolment lives.** The Station link may be enrolled at one gateway and dialled at
another. The enrolment is a Registry document per Station (`station-links`): the key, the serial of
the certificate that proved the enrolment (none for the shared token), a revision that rises each
time the key or its credential changes, the epoch of the newest link and the time. A key that
changes is audited as `station.link.enrol` (the actor `station:ID serial N`, or `shared-token`)
before it is written; the same key again is read and neither written nor audited. The shared token
may not replace what a certificate enrolled (`403`). `ai6ctl stations unlink ID` (`DELETE
/v1/user/stations/ID/link`, needing `config.manage` on the Station, audited as `station.link.remove`)
removes the enrolment; the Station enrols again by its next request.

A Station that has gone dark is forgotten with `ai6ctl stations forget ID` (`DELETE /v1/user/stations/ID`,
needing `station.configure` on the Station, audited as `station.forget`): `409` while it is still
checking in within `[registry.limits.stations] gone_dark_after`, `404` when none is known. It
removes the check-in record only; a Station that checks in again is known again. Every known Station
must have a charge, so a Station's last charge record is refused its removal until the Station is forgotten.

**What keeps a link served.** Each gateway keeps one in-process copy of the enrolments and refreshes it
once every `[unex.gateway] station_recheck` (on SQL by the rows newer than the last read); a link reads
the copy and never the Registry. The link holds while the copy names its key, its enrolment revision and
its epoch (a newer link of the Station, on any gateway, raises the epoch and ends the older one), while
no root has revoked the certificate that enrolled it, and while the shared token is accepted if that is
what enrolled it. It ends within `station_recheck` of any of these changing, on every gateway. When the
copy is older than `[unex.gateway] station_link_staleness` (3 seconds by default; longer is reported as
reported, 0 is refused) because the Registry could not be read, every link ends and the Stations dial
again: a link is served only on what the Registry said lately. A revocation takes effect once the
gateway's trust has read it, which `[secret_trust]`'s refresh interval paces. The gateway also pings each
link (`station_link_heartbeat`, `station_link_heartbeat_misses`) so a link that went quiet ends.

**What is still per process.** Run registrations (a Station registers its Runs again at the gateway it
publishes to) and viewer connections are kept by the gateway that holds them. The input typed into a
Run is mail in the Registry (`station:<id>`), taken at whichever gateway the Station is linked or
polling at, and the controls are read from the Registry by every gateway.
The input typed into a Run goes to the Station that registered the Run, whichever route that Station
polls (`GET /v1/station/inputs/next` names the Station: a certified one by its certificate, one that
holds the shared token by `station=`).

**Several gateways behind one origin.** Each names the same three secrets in `ai6.cfg`
([The gateway's keys](records.md#the-gateways-keys)): `[unex] browser_link_identity` (the key a
Station pins from the answer to its enrolment, which another gateway then answers with), `[unex] pages_key`
(page cookies and view tokens must verify at any of them) and `[unex] agent_link_identity` (a relay pins it).
At start each gateway records its link key in the Registry; one that finds another host's gateway has
recorded a different key reports a `gateway-link-key` degradation.

**What goes over it.** The Station opens a `diptel/1` stream and publishes on it a Run's
registration, lifecycle events and terminal output, numbered as over HTTP, and the gateway answers
each as the HTTP route does (the same status: `404` for a Run it does not hold, `409` for a sequence
it holds, `413` for too much). The gateway opens `orders/1` streams to the Station: each control
and each terminal input is an order that carries its guatiao frame as it is, and the Station answers
with what it did (an applied control, or one it rejected with its outcome and reason; whether a
terminal took the input). Every message is a guatiao value in guatiao's wire form, typed in
`ai6::wire::link`; a terminal frame or a control frame is a bytes field of its message, with no text
form made from it.

**Which transport.** The Station asks the gateway how its link can be dialled (`GET /v1/links`, a
guatiao value) after it enrols. The WebSocket on the gateway's own listener is always offered.
`[unex.link] webtransport` (a UDP address, default none) also makes the gateway listen for Station
links over WebTransport, which needs `[unex.tls]` and UDP forwarded from the public origin's host to
that address's port; the document then lists it first. The Station tries WebTransport and, when the
path to it fails, the WebSocket, with the one proof on either: a certificate or key that is refused
never falls back. With the setting unset no UDP port is opened.

**When the link is lost.** A request that finds the link down, or loses it on the way, is made
over HTTP at once. An event the gateway already held answers `409`, which the Station reads as it
reads it after any lost answer, so nothing is published twice and nothing is skipped; a Run the
gateway no longer holds is registered again and its history replayed, as after a gateway restart.
While the link is up the Station's HTTP polls for controls and input rest, and they resume when it
is not. The link is dialed again with the pauses the other retries use.

**Through the Registry.** The live tracker reads (`/v1/station/source-reads/*`), MCP tool listings and pairing
requests are sealed mail the gateway the person asked at leaves in the Registry and a Station takes at any gateway;
the answer returns the same way. What waits for answers (a pairing request's place, which counts against
`[unex.pairing]`'s per-Station and per-person bounds) is a document in the Registry, so the bounds hold for the site.

**Still HTTP.** Moneypenny's jobs and reports (`/v1/station/assistant/*`), the attach hub, access tokens and
attach grants, and the certificate check are requests, not work the gateway hands a Station, or
need the Station's worker threads rather than one agent; they stay on the routes above.
