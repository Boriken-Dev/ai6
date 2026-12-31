---
kind: tradecraft
topics: [credential, secret, account, pool, login, route]
summary: Secrets, account pools, logins and routes.
---

# Credentials and accounts

The secrets a Run is given, where they come from, and the model accounts it runs on.

## Credentials

Q issues each Run the credentials its loadout names, as leases, and nothing
else of its own: harness keys or tokens, git and forge tokens. The loadouts are `loadout` records of
the configuration provider (Outer Office's Roster page, `ai6ctl`, `/v1/user/roster/loadouts`); in the import form:

```toml
[loadout.007]
secrets = ["anthropic", "forge", "release"]

[secret.anthropic]
env = "ANTHROPIC_API_KEY"                    # default: the name in upper case, - and . as _
                                             # default: provider "file", key "anthropic",
                                             # secrets/anthropic in this directory

[secret.forge]
env = "GH_TOKEN"
provider = "keys"                            # an instance below, or a loaded provider
key = "forge"
operations = ["G"]                          # Operations whose Runs may be leased it, with their descendants

[secret.release]                             # a credential for protected targets
env = "RELEASE_TOKEN"
green_ink = true
kinds = ["release", "push"]                  # approvals that unlock it; default: any
targets = ["tag v*", "origin:refs/tags/*"]   # globs on the approval's target; default: any

[secret_provider.keys]                       # an instance: a provider and its settings, once
provider = "file"
dir = "/etc/ai6/secrets"
```

- A secret is leased to a Run only when the Run's Operation is in the secret's `operations` (an
  Operation covers its descendants): an Agent that works for two Operations holds each one's
  credentials only in that one's Runs, and a lease asked for another Operation's secret is
  refused without its value. A secret that lists none is every Operation's, which the startup log
  names and reports. What a loadout adds to the environment for one Operation alone goes in
  `[loadout.<id>.operation.<operation>] env = { ... }`; a Run's environment is built from the Agent and
  its Operation, never the union of every Operation's. Station variables reach a Run only through
  the `[harness] os_env` allowlist.
- What the Station keeps of a Run's words (a charge's logbook, a Mission's reason and report) has
  every value the Run was given, and anything shaped like a credential, replaced by `[redacted]`. The values of each
  Run of a Mission count until the Mission is over. A Station that takes up a Run it did not start itself, after a
  restart or from another Station, reads again what the Run was given, for this alone; one it cannot read, or whose
  loadout has changed since, is on the Mission's timeline by name (`credential` / `unmasked`).
  `[secrets] redact_retained = false` keeps them as said, and the startup log names that.
- When a Run starts or resumes, the Station leases the Agent's secrets from their
  providers and puts each value in the harness's environment under `env`, replacing what the
  Mission's earlier Run held. A value is never written to disk: not in the safe house,
  the launch record, the Registry, nor on the Theater. The [detached
  wrapper](theaters.md#the-detached-wrapper) hands the environment over through a FIFO; a
  runner keeps it in memory. A Run refuses to start when a provider refuses an
  ordinary secret.
- The built-in providers read each value when it is leased: `file` from a file on the Station
  (`secrets/<name>` in its configuration directory by default; a relative `key` is relative to
  that directory), `env` from the Station's own environment. The environment keeps it less
  private and is logged at start: every process the Station starts on its own host
  inherits it, a harness among them, green ink or not. A provider that leases, such as a vault
  client whose leases expire on their own, revokes what it issued. Leases last an hour (the `station` record's
  `[secrets] lease_ttl`, at most `max_lease_ttl`) and are revoked when the Mission ends or
  its Run stops on that Station; a value already in a harness's environment stays there
  until the harness ends.
- A harness on the Station's own host runs as the Station's user, so it can read what that
  user can, the secret files among them. Keep green ink credentials out of reach of local
  harnesses: give them to Missions on other Theaters, or use a provider the harness cannot
  query.
- A `green_ink` secret is leased only while the Mission holds a live [green
  ink](missions.md#green-ink) approval of one of its `kinds` whose target matches one of its
  `targets`: once per approval, ever (the Registry records the use, so another Station or a
  restart does not lease it again), for no longer than the approval lasts. A green ink secret
  without `targets`, and one served by a built-in provider (whose value a revocation cannot take
  back), is logged at start. The Agent asks with `request_approval`, and the
  credential is in its environment from the next Run start or resume after the
  operator signs. When the approval expires or is revoked, the Station revokes the lease at
  its provider within a scheduler pass (`credential` / `revoked` on the timeline); a provider
  that issues credentials of its own stops honouring it, while a value already in the
  harness's environment stays there.
- A Run the Operation's [exposure](medical.md) policy restricts with `secrets` gets no
  new leases but its harness's model credential: a secret whose `env` is a provider credential
  variable (below). A Mission from a Source is exposed from its start, so this is how it runs.
  The Run is told which secrets it lost, by name and never by value, in a context line at each
  start and resume, and the line tells it to report a step that needed one (a push, a tracker
  or forge write) as failed, never as landed.
- Each lease is on the Mission's timeline (`credential` / `leased`), naming the secrets and
  the approval, never a value.

Credentials already on a Theater outside these leases (a git credential helper, an SSH
agent, a CLI login) are reported; see [Fitting a Theater
out](theaters.md#fitting-a-theater-out).

### Secret providers

A secret's value is read by a **secret provider**, a Guatiao provider of kind `ai6_secret`.
`[secret.<name>]` names one with `provider` (default `file`) and the secret there with `key`
(default the secret's name); whatever further fields that provider declares sit beside them, flat.
`provider`, `key`, `secret`, `env`, `green_ink`, `kinds` and `targets` are AI6's, and a provider
that declares one of them as a field of its own is refused when the Station builds it. Outer Office lists
the providers on its **Vault** page, under **Connections**.

Three are built in, so they work before anything loads:

| Provider | `key` | Settings | Notes |
| --- | --- | --- | --- |
| `file` | a path, relative to `dir` | `dir`, default the Station's secrets directory (`[station.secrets] dir`) | one trailing newline is dropped |
| `env` | an environment variable of the Station | none | reported: every process the Station starts inherits it |
| `inline` | none | none | the value is the field `value`; reported: it sits in the configuration. A setting of a record takes none, and no `[secret_provider.<name>]` record is an instance of it ([A credential typed into a provider's settings](access.md#a-credential-typed-into-a-providers-settings)) |

A fourth, `registry`, keeps a value in the Registry, encrypted under a **scope key**: `key` is the
value's name, and a new value goes under the field `scope` (`global`, `operation:<id>` or
`compartment:<id>`; default `global`). The scope's key is made on the first write and wrapped once for
each Station in the field `stations` (default the Station storing it); every value of the scope is
encrypted under that one key (ChaCha20-Poly1305, bound to the value's name, scope, key ID and
revision), so one write reaches every Station holding a wrap and a ciphertext moved to another name,
scope or revision does not open. A Station is granted by wrapping the key for it, and revoked by
dropping its wrap, replacing the key and encrypting the scope's values again for the Stations that
remain; the revoked Station keeps only what it already opened, so the secret itself should be
replaced at its source. A Station without a wrap is refused, and the last Station of a scope cannot
be removed. A Station makes the provider itself, so it needs a Registry and a sealing key and no
bootstrap file can read from it. A secret reads from the scope it names, `global` when its `scope`
names none, and a value another scope holds under that name is refused (`scope = "any"` takes
whichever, which is what its report says). A Station moves a value an earlier build sealed
separately to each Station under the `global` scope key at start, wrapped for the Stations it was
sealed to; one it cannot open or wrap stays for another Station. The Registry holds only ciphertext
and wraps.

A value is also an **item** of a vault of Guácara's kind: it may have several fields (`username`, `password`, `file`, ...),
a title, a kind and hosts, all encrypted together. A secret names the field it reads with `field` and reads the item's main
one (a login's password) without it. A value that is one secret text stays that text.

**Writing through the gateway.** The gateway holds no sealing key, so it cannot encrypt. `ai6ctl
secret put NAME --scope S --stations a,b` (the value on standard input, never an argument), `rotate NAME`,
`rotate-key SCOPE`, `grant SCOPE STATION`, `revoke SCOPE STATION` and `remove NAME --scope S` each send a
request (`POST /v1/user/secrets/requests`, `config.manage` on `config:secrets`) that the gateway seals to
the Stations holding the scope's key and leaves in the Registry; the first to take it does it with its own key
and answers (`GET /v1/user/secrets/requests/ID`; `ai6ctl` waits `--wait` seconds, 30 by default).
`ai6ctl secret list` shows names, scopes, revisions, key IDs and Stations, never a value, and under them where each `[secret.NAME]` record reads its value from (`file`, `registry`, or the provider or instance it names; shown to a person who may `config.read` `config:secret`). 
`ai6ctl secret migrate NAME --to registry [--dry-run] [--scope S] [--station ID]` moves a secret a record reads from a file into the sealed Registry under the same name (it needs `config.manage` on `config:secrets` and `config:secret`; `--dry-run` needs `config.read` on the second and changes nothing). The Station that takes the request (name the one that holds the file with `--station` when the scope has several) first checks that the scope has a key, that M's signature on its record verifies against the Station's trust root, that it holds a wrap itself and that every Station that does holds it for the sealing key its certificate names now, so each can open the envelope; it refuses a name the Registry already holds a value of, a secret that is not read from a file, and a configuration that takes no change (a directory of files kept by hand). It then seals the file's value under the scope (`--scope`, `global` when none; the scope's key must exist), points the record at the Registry (`provider = "registry"`, `key`, `scope`, keeping `env`, `operations`, `green_ink`, `kinds`, `targets`, `moved_from` and `named_by`), leases the sealed value once through the provider a Run reads it with and compares a SHA-256 digest of it with the file's: the value is never printed, and no answer, error, audit row or record holds it. A lease that fails or a digest that differs restores the record to what it was and takes the sealed value back out, and the answer says so. The file is never touched: the answer says it may be removed once the lease verified. It also says the value sat in a file, where the file, its backups and any copy still hold it, and names the rotation: change the value at its issuer, then seal the new one with `ai6ctl secret rotate NAME` (the new value on standard input); a dry run's plan says the same, and neither says the value or how long it is. `revoke` says what the
Station keeps, and the Station being revoked is never asked to do it.
A request is signed by a key the root certified for requests (M's, or the gateway's, which reads
`AI6_EXPORTS_SECRET_REQUESTER`, a file holding its key and `FILE.cert`; `AI6_EXPORTS_SECRET_REQUEST_LIFETIME`
sets how many seconds a request stays valid, 300 by default). A Station refuses a request that is unsigned,
expired, valid longer than its `request_lifetime_max` (600 seconds by default), altered after it was signed or
signed by another key, and answers why; one dated ahead of its clock by more than its `clock_skew` (120 seconds
by default, which applies to certificates too) is left for later. A gateway without a key leaves requests
unsigned, which only a Station set to accept that acts on.

The gateway trusts none of this to the Registry. `AI6_EXPORTS_SECRET_TRUST` names a trust file like a
Station's (`ai6 secret-trust pin`); without it every request is refused. The gateway plans from a scope key
record only once M's signature on it verifies, and seals a request only to the sealing key a Station's
certificate names (see below), so a Station that publishes its own key under another's name opens nothing; a
listing shows no Stations for a record M did not sign, with why (`refused`). A request names the Registry
state it was asked against, the value's revision or the scope key's ID: a Station refuses it once that has
moved on (ask again), and remembers each request it acted on in `sealing.marks` until its window ends, so one
put back after it was served is not served again. The answer is signed with the answering Station's certified
key; the gateway reports a request done only for such an answer and, for a grant or a revoke, only when M's
record of the scope shows it. Any other answer leaves it `pending` with `unverified` saying why, and a Station
asked still takes it.

Outer Office does the same on its **Vault** page, under **Secrets**: a "Secret values" section lists
names, scopes and revisions, and a person with `config.manage` on `config:secrets` writes a value
(`put`, `rotate`), grants or revokes a Station, or rotates a scope key. The value goes in a masked box that
is emptied when the request is sent, is never shown back and is kept nowhere; the page then reads the
request and shows what was done, or why it failed. A new secret's scope defaults to the chosen Operation's
(`operation:ID`), a value's existing scope when the name exists, else `global`, and can be typed over. To
verify end-to-end on a Station's host that a Station opens a sealed value, run `ai6 secret-trust check NAME`:
it opens the value with the Station's own sealing key and trust, prints only its scope, revision, key ID
and SHA-256 (never the value), audits the check (`secret.check`), and refuses values the Station is not a
recipient of.

Every Station writes the Registry, so its records are not themselves authenticated, and a Station keeps
its own check: `sealing.marks`, beside its sealing key, holds the newest revision it accepted of each
scope key record and each value, and the key IDs a scope has retired. A record older than that, or a key
put back that was replaced, is refused as a rollback; a removed value leaves a tombstone, so its
revisions never start again. Restoring the Registry from a backup makes every Station refuse until its
marks are forgotten: on each Station whose marks are ahead of the restored Registry, stop the Station, run
`ai6 secret-trust forget-marks` (it asks for a yes at a terminal; a script gives `--yes`), and start it.
The command refuses while the Registry shows the Station checking in (within `[registry.limits.stations]
gone_dark_after`) or something listens on `[station] listen` (a Station that cannot reach its Registry
still runs; one started with `--listen` is not seen), says what goes (the Station refuses no rollback, a put-back key record or an answered
request, until it has read each record again after its next start, which makes new marks) and writes
`station.sealing_marks.forget.intent` to the Registry's audit log before it removes `sealing.marks` and
`sealing.marks.lock`, and `station.sealing_marks.forgotten` after. Where the Registry cannot be written to,
it says so and leaves the marks. A Station with no marks file has nothing to forget. A `pins` field (Station to certificate fingerprint) is kept in the key record
and checked each time the key is wrapped again: a rotation wraps to the key the Station's certificate
names now, only after it verifies, and a wrap whose public key is not the opening Station's own is refused. A
write that overlaps a rotation is encrypted again under the new key before it returns; a rotation that
cannot be finished (this Station holds no wrap of the previous key) is an error, and nothing starts over it.
ring keeps its own copy of the scope key for the length of one call and offers no way to wipe it. See
[Logins kept in the Registry](#logins-kept-in-the-registry) for the Station's sealing key.

**Who may read a value.** A Run opens a value kept in the Registry only where its scope allows: a `global` value for any
Run, an Operation's for a Run of that Operation, and a compartment's only for a Run read into that compartment now (asked at
each read, with nothing remembered, and refused when the compartments cannot be read); the crossing is written to the audit
log (`compartment.secret`) before the value is opened, and a failed write refuses the read. A reader that is not a Run (a
listing) opens `global` values only. A new secret that names an Operation (`ai6ctl secret put NAME --operation ID`, the
provider's `operation` field) and no scope is that Operation's. Removing a value through a Vault needs a wrap of its scope's key, so a
Station outside the scope cannot clear a name that way to write its own under another scope (a direct Registry write
still can: see below).

**Who may write a scope key record.** M signs each one (and each rotation step) with Ed25519: the signature covers the
scope, M's epoch, the Registry revision, the key ID and every wrap, and a Station refuses a record that is unsigned,
expired, below the newest (epoch, revision) it accepted, signed for another revision, or signed by a key no pinned root
certified. A person keeps a root key where no Station runs, certifies M's key and the gateway's with it, and pins the
root on each Station; [Certificate trust across a fleet](certificate-trust.md) gives the steps and commands. The trust
file is the Station's own, never a Registry record, so a Registry writer cannot change it, and it is a guatiao value in
guatiao's wire form, not text to edit by hand. A Station that an earlier release left with a JSON one converts it, and
its marks, revocations, succession (`identity.succession`) and peer addresses (`peers/addresses`, both renamed from
`….json`), with `ai6 identity rewrite` while stopped (`ai6 config check` names the files still in the old encoding or
under an old name, and a Station refuses to start on one). M's key is held in a file a vault or HSM agent writes
(`signer_file` in the trust file, its certificate in `FILE.cert`), or, as the fallback the Station reports, sealed in
the Registry to the Headquarters-eligible Stations, any of which can then sign. A Station that saw M's next key at a
higher serial refuses the old one from then on, even before its certificate expires. A Station that holds no key M
signs with leaves a request that changes a scope key record for one that does.

**M's epoch.** M signs in an epoch of its own, kept signed by M beside its key (sealed in the Registry with it, or in
`sealing.epoch` beside a signer file) and raised each time a Station takes the key up, to one above both what is kept
and the highest epoch that Station accepted; a Station then signs in that epoch or a higher one it accepts later. A
Registry writer cannot raise it (only M's key signs it) and cannot push it below what a Station accepted, and the
Headquarters lease, which every Station can write, plays no part. What this enforces is narrow: once a scope's record was
signed in a higher epoch, a Station refuses one signed in a lower epoch for that scope, and a signer still in the lower
epoch is stopped by its own Station before it writes. A former Headquarters that reads the scope's newer record first
signs in that epoch itself, so two signers of one Registry are kept apart by the Registry's revision check, not by the
epoch.

**Station certificates.** A Station's published sealing key says nothing of whose it is, since every Station writes the
Registry. A scope key is wrapped, a harness login sealed, a gateway request sealed and M's key sealed only to the key a
Station certificate names: the root, or M's key certified for `station-sealing`, signs the Station's ID, its sealing key
and the key it signs its answers with (`sealing.sign`, beside its sealing key), with a serial and a validity period; M's
certificate travels with one M issued, and M can make a Station nothing more than a Station. The keys are carried to the
certifying host by hand, since the Registry's copy is what anyone could write
([Certify each Station](certificate-trust.md#step-6)). A grant or login seal to a Station with no valid certificate
is refused, naming what to run; a `pins` entry is an extra check beside it. A Station accepts a higher serial of a
Station's certificate from then on, as it does M's. `uncertified_stations` in the trust file (`ai6 secret-trust pin
--uncertified-stations`) is the reported choice that wraps and seals to a published key with no certificate, as
before. A trust setting outside the policy in force (under the shipped `default`: `--unsigned`,
`--ignore-revocations`, `--uncertified-stations`, no pinned root and the like) is a finding: the Station
logs it at start, writes it once to the audit log as `secret.trust.outside_policy` and sends it at each
check-in in its `settings`.

**Revoking a certificate.** A serial floor retires a key only when the root certifies the subject's next one; to retire
one with no successor, before it expires, the root signs a revocation (`ai6 secret-trust revoke --root root.key
--subject station:ID --serial N --publish`; `--subject m` revokes M's certificate; `--out FILE` writes a copy to a file,
which no command stores later, so the host with the root's key must reach the Registry). It is
kept in the Registry as `secret-revoked/SUBJECT/N`. Each Station and the gateway read those records (at most every
`revocation_refresh` seconds, default 5), take only the ones a pinned root signed, and from then on refuse that
certificate: a scope key record or request M's revoked key signed, a revoked Station's answers, and wrapping, sealing or
granting to it (a Station whose own certificate is revoked says so at check-in). What a Station or gateway read is kept in
`sealing.revoked` beside its trust file, so deleting the record from the Registry does not unrevoke it there. A
revocation that cannot be read stops every use of a sealed secret until it reads, since nobody knows which certificate it
ends: the refusal names it and the command that signs it again, and the Station reports itself degraded (`revocation`).
The gateway says it too, from its own trust: an item that needs a person (`revocation_unread`, one for the site
whichever gateway answers) in the summary Overview, the bell and Moneypenny read, for a person who reads a Station, and
`gateway_degraded` on `GET /v1/stations`; both end when the record reads again. Stations are still believed by the
revocations read before, so one unreadable record locks none of them out. A
Registry that does not answer leaves what was read before. A Registry
writer can still withhold or delete a record before a Station reads it, so a certificate's short validity stays the bound.
`ignore_revocations` in the trust file (`ai6 secret-trust pin --ignore-revocations`) is the reported choice that
passes over them. A Registry with no revocation records behaves as before, and a Station or gateway built before this
ignores the records, so upgrade the gateway and every Station for a revocation to hold everywhere.

**Prompt keys and device keys.** The same chain carries the keys a person's answer to an Agent's request for a secret
is sealed to, so a pipe that relays the answer (the gateway, a proxy, a Station relaying for a runner) can swap in no
key of its own. Nothing yet asks a person for a secret; this is the trust those requests will rest on.

- A Station makes a second key at start, `sealing.prompt` beside `sealing.sign` (a P-256 key, PKCS#8 in base64, readable
  by the Station's user alone, on Windows too, and made so again at start when something opened it). `ai6 secret-trust
  station-keys` prints it as `prompt-key`, `p256:` and its SubjectPublicKeyInfo in unpadded base64url, and
  `ai6 secret-trust certify-station ... --prompt-key p256:KEY` certifies it: the certificate then names the key
  (`prompt`) and carries the purpose `secret-prompts`, and is signed over it. The root or M (certified for
  `station-sealing`) may certify it; one without `--prompt-key` is the certificate every earlier release wrote, and
  verifies byte for byte as before. A certificate that names a prompt key without `secret-prompts`, or the purpose
  without a key, is refused.
- **Upgrade every Station before using `--prompt-key`.** A Station built before this release reads a certificate that
  names a prompt key as unknown and refuses it, and with it everything sealed to that Station.
- **A prompt key is a floor that only rises.** A host that accepted a Station certificate remembers its serial and its
  prompt key, and refuses a later certificate of that Station with a lower serial, or the same serial naming another prompt
  key. A certificate that names none after one that did is therefore refused everywhere until its serial is higher, and the
  key can be dropped only by certifying again under a higher serial. `ai6 secret-trust certify-station` refuses to drop a
  prompt key that the Registry's current certificate for the Station names (when it is given `--publish` or `--config`, so that
  it reads that Registry) unless `--drop-prompt-key` is passed.
- **Several gateways.** Gateways that share a Registry share the nonces, so any of them takes one another gave. They must also
  share `AI6_EXPORTS_SECRET_REQUESTER` and its certificate (the key that signs device certificates, certified for
  `secret-frontends`), and keep their clocks in sync: a device certificate's serial is the gateway's clock in milliseconds (and
  rises within one gateway), and a nonce's end is read against each gateway's own clock.
- A person's device (the P-256 key their app holds) is certified by the gateway, after the person signs in and the device
  proves it holds the key. The gateway's key must be certified by the root for `secret-frontends` (`ai6 secret-trust
  certify --subject gateway --purpose secret-requests --purpose secret-frontends ...`, for the key
  `AI6_EXPORTS_SECRET_REQUESTER` names; the command refuses the purpose for `m` and beside M's own); without it `POST
  /v1/user/secret-prompts/device` answers 409 naming the command. **Upgrade every Station and gateway first**: one built
  before this release reads a certificate that carries `secret-frontends` as unknown and refuses it, and with it every
  secret request the gateway signs, so do not add the purpose to an existing requester certificate until none is left.
  `GET` gives a nonce, kept in the Registry (sealed record `secret-device-nonce/PERSON/NONCE`) so that any gateway sharing it
  takes it: a person may hold `[unex.secret_prompts] nonces_per_person` at once (default 8, `429` past it; two devices enrol
  together), each for `nonce_wait` seconds (default 60), each used exactly once across all gateways (the delete that
  answers true is the compare and swap), and the ones that ended are removed when another nonce is issued (one that ended is also refused, and removed, when it is taken, and a record that cannot be read is removed rather than blocking anyone); `POST`
  takes `{ "nonce": NONCE, "device": KEY, "proof": SIGNATURE }`, the device's signature (P-256, 64 bytes, unpadded base64url) over
  `ai6-device-proof-v1` and, each with a 4-byte length in front, the nonce, the person's ID, the `ed25519:` text of the
  gateway key that will certify it and the device's own SubjectPublicKeyInfo, so a proof made for one gateway is no proof
  to another. Only a person's own sign-in is answered, never an API key of any kind, and only for a person holding
  `secret.provide` or `secret.reveal` on some Operation; each certificate is audited as `secret.device` (the person, the
  device's `sha256:` identity and when it ends). The certificate holds for `[unex.secret_prompts]
  device_certificate_lifetime` seconds (default 28800, never past the gateway's own certificate); a longer one is
  reported, and 0 or a lifetime the clock cannot add to the time is refused.
- A host that is shown a device or Station certificate checks it against the roots it pins and the revocations it read,
  never against what the sender says: the root's certificate for the gateway; the gateway's signature; validity (with the
  clock skew); that the certificate lies within the gateway certificate it was signed under (and names its serial, so a
  renewed gateway certificate lends nothing to an older device certificate); that it is no longer than `device_lifetime_max`
  of `sealing.trust` (default 28800 seconds, and the clock skew on top; a larger value is reported, and 0 is
  refused; the gateway warns at start when its own `device_certificate_lifetime` is longer); and the serial floor, one per
  person and device. A Station certificate signed by a root that also carries an issuer certificate is refused, and no host
  remembers the serial of an issuer it did not verify.
- **Revoking a device.** `ai6 secret-trust revoke --subject person:ID --serial N` retires one certificate (the serial is in
  the certificate), and `--subject gateway` with the serial of the gateway's certificate retires every device certificate
  under it. A stolen device is stopped by revoking its key: `--subject device:sha256:HEX --serial 0` (the identity is the
  `sha256:` that `secret.device` audits) retires every certificate of that key, whatever its serial, and the gateway
  certifies it no more. This stops the device on a host that has read the revocation; it does not end what the person
  signed in to. The real stop is ending the person's sign-ins (disable the account, or end its sessions) so that no
  certificate can be asked for, and letting the certificate's lifetime run out.
- **The limit.** The gateway certifies the device keys, so a compromised gateway can certify a key of its own for a person
  and be sealed a value meant for them, or answer a request with a value of its choosing. Keeping a device key out of the
  gateway's reach (confirming its fingerprint with M) is a decision for the deployment; it is not made here. The
  lifetime above is the bound on a stolen device.

**The relay: who answers a Run's prompts.** A Run's secret prompts have one claimant at a time, and everything that
carries them is in the Registry (sealed records `secret-prompt/RUN/...`), so any gateway sharing it serves any request and
a restart loses nothing; no gateway keeps a claim, a prompt or an answer in memory. The gateway and the Registry hold the
coqui-acp messages as the JSON text they were sent as and read none: a schema, and ciphertext sealed to a key only the receiver
holds. Only a person's own sign-in is answered, never an API key.

- `GET /v1/user/runs/RUN/secret-prompts` gives who holds the Run (generation, person, device, `seen`, what they may answer),
  what an Agent asked while no one did (`wanted`), how many prompts wait and, **to the claimant only**, the prompts. The
  claimant's read says they are there (`seen`) and takes their current rights: a delivery of a shown secret is read out
  only to a person who holds `secret.reveal` on the Run's Operation at that read, a request only to one who holds
  `secret.provide`. `GET /v1/user/secret-prompts` lists the Runs with something wanted and no claimant, for a person who
  holds either action on their Operation.
- `POST .../claim` takes `{ "chain": DEVICE_CHAIN }`, the answer of the device route, and checks it again against the root the
  gateway pins and the revocations: it must hold, and **its person must be the signed-in caller**. The caller must hold
  `secret.provide` or `secret.reveal` on the Run's Operation (the claim records which). Over another's live claim it needs
  `secret.provide`, raises the generation, drops the prompts of the claim it replaces and is audited `secret.takeover`; a
  claim of an unclaimed Run, `secret.claim`. A claim ends, by whoever reads next, when its device certificate ran out, was
  revoked or names another person (`secret.lapse`), or when the claimant no longer holds the actions they claimed with
  (`secret.rights_lost`), or at a release (`secret.release`): the generation rises and its prompts go, and **the person who
  held it is told why at their next read** (`ended`: `taken_over`, `released`, `expired` or `rights_lost`, and by whom).
  A gateway or Station that **cannot check** a chain (no root pinned, the revocations unreadable) answers `503` and ends
  nothing: only a certificate that does not hold ends a claim, never a failure to look.
- `POST .../release` ends the claim: the claimant's, or any person's with `access.manage` on the Run's Operation.
  `POST .../REQUEST/answer` takes `{ "answer": MESSAGE, "signature": SIGNATURE }` only from the claimant,
  signed by the device they claimed with: P-256 over `ai6-prompt-answer-v1` and, each with a 4-byte length in front, the
  Run's ID, the request's ID, the claim's generation (8 bytes) and the SHA-256 of the answer's JSON text exactly as sent. The
  caller's rights on the Operation are checked again for the prompt's kind (`secret.provide` for a request, `secret.reveal`
  for a show), and a claimant who holds neither any more is removed. A refused answer leaves the prompt pending (`403` for
  another person or device, a signature that does not hold or a right that is gone; `409` for a prompt already answered or
  posted under a claim that ended; `404` for none; `413` past `[unex.secret_prompts] message_bytes`). An answer already there
  whose own signature does not hold is replaced, so a record put in its place cannot keep the real one out. Audited
  `secret.answer`: names and IDs, never a payload.
- `POST .../claim` also takes `"generation": N`: the claim must still be at that generation, or the answer is `409` ("the
  claim changed: read it again"). A frontend sends the generation the person saw when they confirmed a takeover or a renewal,
  so a confirmation never displaces a holder who claimed since.
- `GET /v1/user/secret-prompts/trust` gives a signed-in person the public statements a device checks on its own before it
  signs a nonce or answers: the gateway's device-signing certificate (`gateway`, `null` when the gateway has none) and the
  root-signed revocations it has read (`revocations`). A device checks both against the keys its own trust store holds and
  never takes the gateway's word for the root.

- **Only the Run's own Station.** A prompt is shown and answered only when it names the Station the Run's record says holds
  it and carries a certificate for that Station (`station:ID`): another Station that writes a prompt into the Run's records
  is neither listed (nor counted) nor answered.
**Outer Office as the device.** Outer Office keeps the person's device key and trust store on the device, never on the
gateway: on desktop the key is a P-256 PKCS#8 file, owner-only, under Outer Office's local data directory
(`outer-office/secret-prompts/`) that `ai6ctl secret-device` opens and signs with (so the program is needed, as for the
Moneypenny link), and on the web a non-extractable WebCrypto key in IndexedDB. The trust store holds `{ key, reach, added,
by }` entries (`only-this-key`, or `what-it-signs`); `[oo.secret_prompts] roots` lists the Ed25519 keys a deployment trusts
to certify prompt identities, which are in from the start. A chain that ends outside the store shows its certificates and
offers "only this key" first, and a wider answer asks again. The Run's page claims, releases and takes over the prompts,
checks each Station's chain (dates, revocations read through the gateway, the issuer's serial floor) before drawing a form,
and shows the checked chain with the form.

- A person who holds neither action anywhere is answered `403` whether the Run exists or not; one who holds an action
  somewhere hears `404` for a Run that is not there and `409` for one that ended.
- The Station's side is `ai6::station::server::PromptRelay`. It reads the claim and checks the device chain again at every
  read (against the root it pins and its revocations; no floor of serials: a newer certificate of the same key, seen on
  another Run, ends no claim), posts a prompt under the claim's generation, polls every `[station.secret_prompts] poll`
  seconds for the answer and returns it only when the claim is still the same one, **on the same device**, before and after it
  takes the answer, and the answer is of that generation and signed by that device. It returns nothing at its wait (at most
  `longest_wait`), or an error when the claim ends or the Run does; at the Run's end its records go. When no one holds the Run
  it writes `wanted`, which lapses after `longest_wait`. The device's signature is checked by the gateway and by the Station,
  so neither has to trust the other.
- **Settings and which values are reported.** `station` `[secret_prompts]`: `poll` 1 (a pace), `presence` 60, `longest_wait` 180,
  `message_bytes` 80 KiB and `pending_per_run` 8; `unex` `[secret_prompts]`: `message_bytes` 80 KiB and `seen_every` 15 (a
  pace: a claimant's reads are written that often at most, so keep it near a quarter of the Stations' `presence`).
  A longer `presence` or `longest_wait`, and a larger or unbounded `message_bytes` or `pending_per_run`, are
  reported; 0 is refused.
- **A Run's secret tools.** A `field` or `00` Run (not a `desk` Run, and not one held to reading) lists `secret_request`,
  `secret_use` and `secret_show` from `coqui-acp-secrets`; the Station builds one `Secrets` per claim. It opens the session
  `RUN/0` when the Run is bound, ends it and opens `RUN/GENERATION` at every change of claimant (a takeover, a release, a
  certificate that ran out), and ends it when the Run ends however it ends, so a handle belongs to one claim and dies with
  it. Each call looks the Run's session up when it is made. Prompts go to the claimant's device through the relay and come
  back sealed to a key only the Station holds for that request; the Agent holds a handle, never the value. A request made
  while no one holds the Run is answered `no_one_present` and lists the Run for a person to claim (the record names the
  method only: what the Agent asked is asked again once someone holds the Run). The tools offered follow what the claimant
  holds: `secret_show` exists only for a claimant with `secret.reveal`.
- **A use is green ink.** Writing a secret to a file, putting it in a command's environment and showing the output of a
  command each raise green ink of kind `secret-use` with the whole action (the file, the command in full, the program by
  full path, the folder and the notice about it) and wait for the person: allow once, allow for this Run (the same action on
  the same secret is not asked again), or refuse. The step's target is the action's summary and a digest of its whole
  text, compared as exact text; no class authorisation and no `unattended` list approves it, so `licensed` asks as `strict`
  does. A Mission is not held while it waits: the Run is inside the tool call.
- **Audit.** `secret.stored`, `secret.asked`, `secret.bypassed`, `secret.decided`, `secret.wrote`, `secret.ran`,
  `secret.shown`, `secret.recalled` and `secret.ended` name handles, fields, paths and commands, never a value. A setting of
  the crate that differs from its default is reported as a non-default value at the Station's check-in.
- **`ai6ctl run secret-prompts answer RUN`** makes this machine the person's device: it keeps a P-256 key (`--device-key`,
  default `ai6ctl/device.key` in the configuration directory, readable by its owner only), gets the gateway's certificate
  for it (`--person`, `--gateway-key`), claims the Run and answers each prompt. A prompt is answered only when its Station's
  prompt key is one named with `--station-key p256:...` (what `ai6 secret-trust station-keys` prints); a requested value is
  typed at the terminal with no echo, sealed to the Station's key and signed, never an argument or an environment variable.
- **Floors.** The gateway checks a device chain with no serial floor, because a floor in one process would not be shared by
  another gateway, and the Station keeps none for a claim it holds. The frontend keeps its own.

**What a Registry writer can still do.** Value records and the request, claim and answer records are not signed, so a
Station that writes the Registry can delete or tombstone a value, or remove a request before it is served: every reader
then gets "not found" and nothing of the value is read or changed. This is availability, not secrecy, and it is the limit
of a Registry every Station writes directly; keep the Registry's own credentials per Station and revoke a Station's there
too.

Two providers that read from a store the person already uses ship as libraries beside the Station
(`ai6-secret-system`, `ai6-secret-bitwarden`; build them with `cargo build -p ai6-secret-system -p
ai6-secret-bitwarden` and list the libraries under `[station.plugins]`):

| Provider | `key` | Further field | Settings (the instance) |
| --- | --- | --- | --- |
| `system` | the entry's name | none | `service` (default `ai6`; the namespace entries live under), `program` (Linux: the `secret-tool` program), `timeout_secs` (default 30) |
| `bitwarden` | the item's name or ID | `field`: `password` (default), `username`, `notes`, `uri`, `totp` or `custom:NAME` | `program` (default `bw`), `server`, `allow_http`, `data_dir`, `session` or `password`, `client_id` and `client_secret`, `timeout_secs` (default 60) |

- **`system`** is Windows Credential Manager (a generic credential `<service>/<key>`, the value as
  UTF-16) and, on Linux, the Secret Service through libsecret's `secret-tool` (attributes `service`
  and `account`; the value goes in and out on the program's standard input and output). It also
  stores, so Outer Office's masked box can keep a value there. Reproduced: Windows 11 (Credential
  Manager) and Linux with a stand-in `secret-tool`; the Secret Service itself has been
  reproduced only where a person's run of the live test (below) says so. macOS's Keychain is not
  implemented, and the provider refuses to build on any other platform. It keeps no revision.
- **`bitwarden`** reads one field of one item of a Bitwarden or Vaultwarden vault through the
  `bw` command line, which decrypts on the Station's host. An instance sets `session` (the key
  `bw unlock --raw` prints) or `password` (the master password, to unlock with), and with
  `client_id` and `client_secret` logs the CLI in first when it is not. The three secrets are
  [secret references](#secret-providers) the Station reads when it builds the instance, held in memory,
  and reach `bw` in its environment (`BW_SESSION`, `BW_PASSWORD`, `BW_CLIENTSECRET`), never in an
  argument; a `BW_*` credential in the Station's own environment is not passed on. A session
  from an unlock is kept and replaced once when it lapses. `data_dir` gives the CLI a state
  directory of its own, which a provider that logs in needs so it never logs out a CLI a person
  uses; `server` points that CLI at a Vaultwarden and is refused when the CLI is logged in to
  another. A server address is `https`; `allow_http = true` accepts `http`, the reported choice for a
  lab. It reads, and does not store or lease. A stale read follows the CLI's own vault copy: run
  `bw sync` where it is out of date.

```toml
[secret_provider.vault]
provider = "bitwarden"
server = "https://vault.example"
data_dir = "/var/lib/ai6/bw"
client_id = "user.00000000-0000-0000-0000-000000000000"
client_secret = { provider = "file", key = "bw-client-secret" }
password = { provider = "file", key = "bw-master" }

[secret_provider.local]
provider = "system"
service = "ai6"

[secret.forge]
provider = "vault"
key = "forge token"
field = "password"
env = "GH_TOKEN"

[secret.signing]
provider = "local"
key = "signing key"
env = "SIGNING_KEY"
```

Others load from `[station.plugins]` like any provider, under the same checks. A provider may lease
(a vault whose leases expire): the Station then asks for a lease of the lease's time and revokes it
when the lease ends; a provider that does not lease is read.

A provider library of [Guácara](https://github.com/Boriken-Dev/guacara) (kind `guacara_secrets`) loads the same way and is an
instance like any other. A secret's `key` is the item, by its ID or its exact title, and `field` its field; without `field` the
item's main one is read, a login's password. **Name an item by its ID wherever somebody else writes to the vault:** a title is
no more than text, and whoever may add an item there can give theirs the same one. An item or a field that is not there, a title
two items have, a locked vault and an item that holds a browser's session are refused. Nobody is asked at the Station: a vault
that needs opening says in its settings what opens it. Each read ends after 60 seconds. Its programs get the Station's `PATH`
and folders and no other variable of the Station's.

An item its provider lends (it offers `check_out`) is checked out for the lease's time, read under that check out and checked in
when the lease ends; while a Run has it, others may have to wait. Leases of one Station that stand on the same check out give it
back with the last of them. An item somebody else has checked out, or that somebody must allow first, is refused. Every other
item is read.

A provider that asks another machine (Guácara's `remote`) needs that machine's address in its record. To have it ask the
Guácara on the Station's own machine instead, say so, and leave the address out or name a pipe, a socket or a loopback
address:

```toml
[secret_provider.here]
provider = "remote"
ask_this_machine = true
```

`ask_this_machine` is off by default. The secrets then come from whatever answers at that Guácara's usual socket for the user the
Station runs as, or at the one `GUACARA_SOCK` in the Station's environment names. Without it an address of this machine
(`pipe:`, `unix:`, `localhost`, `127.0.0.0/8`, `::1`) is refused like a missing one.

**Where a secret provider asks** is said by its `provider`, by `ask_this_machine` and by each setting its schema gives a use
(an address, whom to expect there, whose key to show) or marks as a destination, and by its other texts that are neither a
secret nor a secret's name: a path, a folder, an account. Whoever answers there says what the secrets are, so:

- A new `[secret_provider.<name>]` and a change of any of these need `config.manage` on `config:secret`, also when the record
  names no secret itself ([Naming a stored secret](access.md#naming-a-stored-secret)). A number or a switch, such as a wait,
  needs only the right to the record.
- The policy reports a provider that asks the Station's own machine, by the switch or by an address
  (`facts.secrets.providers_asking_this_machine`), and one with a path outside the Station's secrets directory
  (`facts.secrets.providers_outside_secrets_dir`). A name that only the resolver leads back to this machine is not told.

Guácara has providers of its own with the IDs `system` and `bitwarden`, which are not the two above. **Its `system` cannot read
what `ai6-secret-system` wrote, nor the other way round, with the same `service` either: every value has to be stored again.**
A record moves from one to the other by hand. Load one library for each ID: of two, the first that loads is used.

| | `ai6-secret-bitwarden` | Guácara's `bitwarden` |
| --- | --- | --- |
| Reads through | the `bw` program | the server itself; no program is needed |
| Settings only it has | `program`, `data_dir`, `session` | `email` (needed to unlock), `identity_url`, `api_url`, `device_id`, `ttl_secs` |
| `field = "totp"` | the seed | the code of the moment; the seed is `totp_seed` |
| A custom field | `custom:NAME` | `NAME`; one named like a field of the item itself is not reached |
| No `field` | the password | the password, else the notes |
| `username`, `notes`, `uri` (the first) | the same | the same |

A server sees each start of Guácara's provider as a new device unless `device_id` holds a UUID of the Station's own.

| | `ai6-secret-system` | Guácara's `system` |
| --- | --- | --- |
| `service` when not set | `ai6` | `guacara` |
| Settings only it has | `program`, `timeout_secs` | none |
| An entry | one value under `<service>/<key>` | an item of several fields, in a form of its own |
| Systems | Windows, Linux | Windows, macOS, Linux |

Take the library of a provider that asks another machine's Guácara, such as its `remote`, from the release that machine runs,
and replace it when that Guácara is updated: two releases may speak differently on the link, and then they cannot connect.

`[secret_provider.<name>]` is an **instance**: a loaded provider (`provider`) and its settings,
flat (but for `ask_this_machine`, above, which is the record's own), written once and named by many
secrets. It is global, or one Station's own when that Station's path or address differs. An instance may not take the name of a built-in or a loaded
provider, and its `provider` is a loaded provider, never another instance. A setting its provider
marks sensitive (a run, a password) is itself a secret reference, `{ provider = "file", key =
"…" }` or `{ secret = "name" }`, read when the instance is built; one that leads back to the instance
is refused. The Station builds each instance once and keeps it until its record changes.

A provider's own error text is never shown, since it could quote what it was given: a lease it
refuses is `secret backend request failed`, and a provider the Station cannot build is logged by
name with its reason withheld.

### Values that are no secret

`env` on a loadout gives each Run it is assigned to values that are no secret, most often the
`PATH` its tools are found on:

```toml
[loadout.007]
secrets = ["anthropic", "forge"]
env = { PATH = "/opt/tools/bin:/usr/bin:/bin", TZ = "UTC" }
```

- A harness's environment is what AI6 gives it and nothing of the Station's own but its `PATH`, for a Run that is
  given none. Set another here or in the Agent's own `[agent.<codename>.env]`; a loadout's value wins over
  the Agent's for the same name, and a start or resume request's wins over both. The harness itself needs no
  `PATH`: the Station [finds it](missions.md) as it finds the Theater's harnesses, and starts it by its whole path.
- **The platform's own variables are added.** A process on Windows cannot start without a few
  (`SystemRoot`: Claude Code exits at once without it), and none of them is secret, so the Station
  gives every harness the ones `[harness] os_env` names (`SystemRoot`, `windir`, `ComSpec` and
  `PATHEXT` by default) from its own environment, wherever the Agent's or loadout's `env` does not
  set the name. Change the list in the `station` record; an empty one passes none.
- **Exposure does not take it away.** A Run an Operation's [exposure](medical.md) policy
  restricts with `secrets` loses its secrets, which is how a Mission from a Source runs under
  `strict`, and keeps this table. A `PATH` given as a secret would be lost with them.
- **A value here is config, and anyone who can read the record reads it** (`ai6ctl get
  loadout 007`, the database). Put tool locations, modes and proxies without credentials
  here. Never a token, a password, a key or a URL that holds one: those are a `[secret.<name>]`.
- To keep that mistake from being made by name, a loadout is refused at load when an `env` name, in
  any case, is a provider credential's variable (`ANTHROPIC_API_KEY`, `CODEX_HOME` and the rest of
  [`CREDENTIAL_VARIABLES`](#account-pools)), the variable of any `[secret.<name>]` or of a secret a
  loadout names, a pool account's, or starts with `AI6_`. A value holds no control character and is
  within `[provider] loadout_value_chars`, like the rest of the document; the refusal names the
  variable and never its value.
- A [Chief of Staff review](agents.md#chief-of-staff) and [Moneypenny](assistant.md#where-she-runs) keep only
  what reaches the model of this table too, `PATH` among it. Moneypenny takes the loadouts her
  `[assistant] loadouts` names, as a charge takes its own.

## Account pools

Several provider accounts can be shared by every Station, each Run drawing one, so
work spreads over the quota that is left and a limit on one account does not stop the
others. Pools are `pool` records beside the loadouts (edited the same ways); in the import form:

```toml
[pool.claude-team]
handler = "claude"              # the AgentHandler whose Runs draw from it
operations = ["ai6-*"]          # globs on Operation IDs or an ancestor's; default: every Operation
outside_operations = true       # with named Operations: also M and the Stations' own charges
strategy = "headroom"           # or "round_robin" or "priority", or several in order

[pool.claude-team.account.alice]
kind = "claude-oauth-token"     # from `claude setup-token`
secret = "alice-token"          # a [secret.<name>]; default: the account's name
max_concurrent = 2              # Runs at once on its login, across every Station; default: no limit
priority = 1                    # ties, and the priority strategy; default 0

[pool.claude-team.account.bob]
kind = "config-dir"             # an existing login, for a plan that issues no token
dir = "/srv/logins/bob/.claude"

[pool.codex-team]
handler = "codex"
login_command = ["codex"]       # the program that logs Codex accounts in; default codex

[pool.codex-team.account.carol]
kind = "openai-api-key"         # a kind an account provider defines; see below
secret = "carol-key"

[pool.claude-team.account.gateway]
provider = "gateway_accounts"   # only for a kind AI6 maps to no provider
kind = "gateway-key"
[pool.claude-team.account.gateway.settings]
base_url = "https://gateway.example"
api_key = { secret = "gateway-key" }   # a credential names a secret, never holds the key
```

The harness's own kinds are one of these:

| `kind` | The harness reads it as |
| --- | --- |
| `claude-oauth-token` | `CLAUDE_CODE_OAUTH_TOKEN` |
| `codex-access-token` | a `CODEX_HOME` the Station makes for the Mission and logs in with `codex login --with-access-token`, the value on standard input |
| `config-dir` | `dir` as `CLAUDE_CONFIG_DIR` (handler `claude`) or `CODEX_HOME` (`codex`) |
| `harness-login` | nothing is handed over: the harness uses the login it has where it runs, and the account only counts its use and its limits, so several routes can share one budget. With `files`, the login is [kept in the Registry](#logins-kept-in-the-registry) and written under a home of the Run's own |

They take no `provider` and no `settings`.

**Kinds an account provider defines.** Any other `kind` is one an account provider offers, and an account of it is
`provider`, `kind` and that kind's own `settings`, which the Stations report with the schema the provider derives
from its settings (Outer Office draws the form from it). A provider's settings are the provider's, so a key the kind
does not have is refused, naming the provider and the key. `provider` may be left out for a kind AI6 maps to one
provider, never to whichever offers it:

| `kind` | `provider` | Provides |
| --- | --- | --- |
| `anthropic-api-key` | `anthropic_accounts` (`coqui-acp-anthropic`) | `anthropic-api` |
| `openai-api-key` | `openai_accounts` (`coqui-acp-openai`) | `openai-api` |
| `api-gateway` | `api_gateway_accounts` (`coqui-acp-gateway`) | the standards its `standards` setting names |
| `litellm` | `litellm_accounts` | `anthropic-api`, `openai-api` |
| `openwebui` | `openwebui_accounts` | `anthropic-api`, `openai-api` |

A pool that spells the OpenAI key `codex-api-key`, as an earlier build did, is refused, and the message names
`openai-api-key`. A Station that does not load a provider cannot use its accounts, and says so when a Run would draw one.

- **Credentials.** A setting the kind's schema marks `x-sensitive` or `writeOnly` is a credential. It holds `{ secret = "<name>" }`,
  a `[secret.<name>]` leased for each Run like any loadout secret. A kind with one credential and none named reads the
  account's `secret`, else the secret named like the account. A credential written in the record is refused
  unless the pool says `allow_inline_credentials = true`, which is off by default; a reference of any other form (an
  inline `{ provider, key }`) is never read for an account, whatever the pool says. Where no host describes the kind,
  only `{ secret = "<name>" }` is stored while the setting is off. Each account that holds a value written in its record
  is reported (`pool.<id>.account.<name>.inline_credential`), and the pool's own setting is reported too.
  **The gateway never stores such a value in the clear.** When it takes the write of a pool that allows them, it asks the
  Stations that hold the pool's `credential_scope` key (`global` unless the pool sets `operation:<id>` or
  `compartment:<id>`; the report's line names it) to put each value as a Registry secret, then stores the pool with
  `{ secret = "pool.<pool>.<account>.<key>.<8 hex>" }` in its place and a `[secret.<name>]` record naming the `registry`
  provider and that scope. The person needs `config.manage` on `config:secrets` besides the pool's own rights. With no
  Station to ask (the scope has no key yet, no Station is certified) the write is refused and nothing is stored; an
  account of a kind no Station reports that holds a text is refused too, since its credentials cannot be told from its
  other settings. The answer lists what moved, with the request to read the answer of at
  `GET /v1/user/secrets/requests/<id>`, and `dry_run` lists what would. A later write that replaces a value asks the old one
  removed. A value that reaches the store another way (a record written in a configuration directory, or stored before
  this) is read as before and reported, and the next write of the pool through the gateway moves it. A moved credential is
  shown as its reference, a value still in a record as `<redacted>`, a write that sends `<redacted>` back keeps the
  stored value, and the placeholder is never stored in a credential's place. A setting whose provider's schema declares it
  by a reference that leads nowhere is shown as `<redacted>` too, and stays in the record as it is. A stored value or a moved credential's
  reference is kept only while nothing else in the account's settings but numbers and durations changes (a port
  counts as part of an address), and its provider and kind stay ([reading a credential back](access.md)). A secret the gateway made is marked
  (`moved_from = "pool:<pool>/<account>/<setting>"`): when a write no longer names it, or its pool is removed, it is
  retired and kept, never deleted at once, and a sweep every gateway runs asks its value removed only once the
  request that put it and the one that put its replacement are done, and deletes the record when the removal is
  done, so two quick writes leave one value and a replacement that is not stored leaves the old one usable. The
  write needs `config.manage` on `config:secrets` and on `config:secret`, refuses a `credential_scope` of an
  Operation the pool does not list by its ID, and reports in the answer each moved secret that lists no
  `operations`. A credential in an account that signs in is refused, whatever its kind. **Before deploying this,
  confirm that no stored pool record holds a text in an account's settings (a pool stored by an earlier build may);
  if one does, save each such pool once through the gateway, which moves the value, or name a secret in its place.**
  Of an account of a kind no Station reports, the gateway refuses any value that is not a `{ secret = "<name>" }`
  reference or a boolean, nested or not, whether or not it signs in, since it cannot tell which setting is a credential.
  Only the request's copy of a value is wiped once it is asked; the copies the gateway holds while it reads and rewrites
  the pool record are not. A Station gives such a secret only to the setting it was moved from and to the places a person
  with `config.manage` on `config:secret` named it in ([Naming a stored secret](access.md#naming-a-stored-secret)).
  A person cannot write the marks of a secret the gateway made (`moved_from`, `named_by`, `put_request`,
  `retired`, `remove_request`, `remove_attempts`, `remove_after`); a mark names the configuration scope, the pool, the
  account and the setting, and a secret is retired only when no pool of any scope and no other record names it. The
  sweep runs at `[unex.moved_credentials] sweep_every` (30 seconds) whatever the provider poll is, stops asking for a
  value whose removal failed `remove_attempts` times (5; more is reported) and reports it, and removes values of a
  moved name that have no record and no pool, once they are older than a request lives.
- **Credentials from the provider's sign-in.** `credentials = "sign-in"` (the default is `secret`) takes them from the
  sign-in the provider itself offers instead of from loadout secrets: LiteLLM's SSO (`litellm-sso`, a page opened in a
  browser on the host that runs the command, with a loopback redirect) or its key form (`litellm-key`), and Open WebUI's
  email and password (`openwebui-password`), LDAP (`openwebui-ldap`) or key form (`openwebui-key`). An account of this
  source names no `secret` and no `{ secret = "<name>" }` setting, and a credential written in its `settings` is refused
  even where the pool allows inline credentials. What the sign-in made is sealed in the Registry like a harness login,
  and renewed by the provider ([Credentials from a sign-in](#credentials-from-a-sign-in)).
- **Which harness takes it.** The standards an account provides decide. A pool keeps its one `handler`, and an account
  is accepted in it exactly when the handler's catalog accepts one of the standards the account provides: Claude Code
  takes `anthropic-api`, and Codex takes `openai-api`. The refusal names both lists
  (`handler "codex": this harness takes no account of that kind: it accepts codex, openai-api, and the account
  provides anthropic-api`). Any other handler refuses an account of such a kind. The Station checks again when a Run
  claims the account, asking the provider what the account's settings make it provide. An account that provides both
  standards (LiteLLM, Open WebUI) may be listed in a Claude pool and in a Codex pool.
- **What the harness is given.** Only the credential the standard's slot takes, set as its variable
  (`ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`) or, for an OpenAI key, logged in to a `CODEX_HOME` the Station makes for
  the Mission with `codex login --with-api-key`, with the account's `base_url` and no other setting: Claude Code is given
  it as `ANTHROPIC_BASE_URL`, and Codex reads it as `openai_base_url` from that home's `config.toml`. The `base_url` is
  the account's alone: every endpoint variable of the Agent's or the Operation's environment (`ANTHROPIC_BASE_URL`,
  `OPENAI_BASE_URL`) is removed from a Run on such an account and not put back, so an Agent cannot redirect an
  account's key, and a kind whose address has no default (`api-gateway`) is not handed over without one. A kind's
  `by_standard` table (`api-gateway` has one) may name another address for a standard and the credential key the harness is
  given the key under: `auth_token` sends it as `ANTHROPIC_AUTH_TOKEN`, a bearer token, where `api_key` sends `ANTHROPIC_API_KEY`. An
  account of such a kind takes no `env`. An `http` address that is not this machine's is accepted and reported as a
  report (`pool.<id>.account.<name>.base_url`). Each kind's `notices` (what using it brings with it) are logged when a Run
  starts and shown with the account on the pool board.
- **Usage and models.** The Station asks the provider that keeps the kind, with every credential the account holds and
  its settings. `anthropic-api-key` and `openai-api-key` have their vendor's provider, which lists the key's models from
  the vendor's own `GET /v1/models` and reads its rate limits from the response headers and a gateway's `/key/info`,
  with no Claude Code or Codex process. An `api-gateway` account reports no plan limits (a gateway has no standard way to
  read them), and a kind whose address has no default (`api-gateway`'s) is not read for
  an account that names none, and says `no endpoint`: a credential is sent only to the address its Runs use.

**Account providers in a script.** A provider written in a script serves the Guatiao kind `ai6_account_provider` (a
library that declares `account_provider` is refused: that kind's grant carries the account's credential and its calls
are lent no host, so nothing a script did with it could be audited). It is coqui-acp's account provider with one more
argument on `login`, `renew`, `watch`, `usage`, `models` and `signed_in`: a **host** the Station lends for that call
alone. A script library passes the same pin, publisher and `strict` checks as every other, and is chosen by an
account's `provider` like any other; it may not take the ID of a provider AI6 maps a kind to (`anthropic_accounts`,
`openai_accounts`, `api_gateway_accounts`, `litellm_accounts`, `openwebui_accounts`), which is refused and shown as
unavailable.

- **Sandbox.** JavaScript, WebAssembly and Luau libraries run in a sandbox that reaches nothing the host does not lend.
  **A Python or Lua library serving `ai6_account_provider` runs with the Station's privileges**: it is allowed, and
  reported at check-in (`<library> (python) serves ai6_account_provider and runs with the Station's
  privileges`). Every script source that serves one runs its calls under limits (5 000 000 operations and 120 000 ms)
  for each of `operations` and `time_ms` the source's own settings (`limits`) do not give.
- **No credential in the grant.** A script is handed the account's settings and no credential. It reaches a secret only
  through `host.secret`, which is audited. Native providers keep their grant as before. A script gets only secrets the
  account names as `{ secret = "<name>" }`: a credential written in the record (`allow_inline_credentials`) is not lent
  to a script.
- **What the Station keeps of a provider's error and report.** Every credential the call was granted or leased is removed
  from the error (which is cut to 512 bytes) and from every string of a usage report (the account, the reason, the
  sources and each bucket's id, label, group, models, unit and evidence) before it is stored, logged or shown.

A Rust provider of `account_provider` is wrapped as it is and is lent nothing, and keeps the Station's process-wide HTTP
client, so the lookups below are for scripts only.

The host answers three things:

- **`host.context()`** says where the call runs: `station`, and, when the call has them, `operation`, `pool`,
  `account` (`pool/account`), `run` and `agent`. A plan usage read is made for the Station: it names the pool and the
  account, and the Operation only when the pool is open to exactly one by its ID (a pool open to every Operation, to
  several, or to a pattern is read for none of them). It names no Run. `egress` is absent.
- **`host.egress("")`** is the call's own place to send requests from, and no other: the Station's own client, straight
  from the Station: an environment proxy (`HTTP_PROXY` and the like) is never used, since it would resolve the target
  itself, past the check of the address a request connects to. Any other id is `not_found`: an Operation cannot lend its egress to another Operation's
  accounts. A request through a Run's Theater is not offered: a fetch is made from the Station, whatever the Run.
- **`host.secret(name)`** answers a loadout secret the call's own account record references, by the secret's name or by
  the credential key of its kind that reads it (`api_key`), from the lease the Station holds for that call. **Any other
  name is `not_found`**, as is every name for a call with no account. The audit record `account.host.secret` (resource
  `pool:<id>`, target the secret's name, once for each secret of a call) is written before the value is returned, and a
  lookup that cannot be audited is refused. When the pool is open to exactly one Operation the record names it, so that
  Operation's administrators read it with the rest of its audit.

**A fetch** takes a method (GET, HEAD, POST, PUT, PATCH, DELETE or OPTIONS), an address (`http` or `https` only),
headers and a body, and answers the status, headers and body as they came. A redirect is handed back and never
followed.

- **Where it may go.** Only to the scheme, host and port of the values the account's own record gives to the
  settings its kind marks as an address (`endpoints[].key`, or `format: uri`), so an account's key goes only to the
  address the account names. A kind's endpoint defaults are the provider's own words and count only for a native
  provider of a kind AI6 itself maps to it (the table above): a script's declared default is no origin. `station.accounts.host_fetch_origins = "any"` lets it go to any other address and is reported.
- **What it never reaches.** Link-local and cloud metadata addresses (`169.254.0.0/16`, `fe80::/10`,
  `169.254.169.254`, `fd00:ec2::254`, `fd20:ce::254`, `0.0.0.0/8`, the other clouds' metadata services and the NAT64
  forms of these), whoever asks and even when the account
  names one; and, unless it is the account's own origin, loopback and private networks. The address is checked as the
  connection is made, whatever the name resolves to then, and an IPv4-mapped address counts as its IPv4 address.
- **How much.** A request body and an answer are each held to `host_fetch_bytes` and a request to
  `host_fetch_timeout`. A failure says what failed in words that name no address.

**What one call may do.** At most `host_secret_lookups` lookups and `host_fetches` requests; past them the answer is
busy. The first `host_refusals_audited` refused lookups of a call are audited one by one, with a fixed target (the
length of the name asked, never the name, since a provider could ask with the credential itself: `(not this account's,
18 bytes)`), and the rest are counted in one `account.host.refused.capped` record. A target that holds a value the call
leased is never written. When the call is over every lookup answers gone.

| Setting (`station` record, `[accounts]`) | Default | Reported when |
| --- | --- | --- |
| `host_fetch_origins` | `account` | `any` |
| `host_fetch_bytes` | 1 MiB | a larger value, or `null`; 0 turns fetches off |
| `host_fetch_timeout` | 30 seconds | a longer value, or `null` (0 is refused as unworkable) |
| `host_secret_lookups` | 8 | a larger value, or `null`; 0 lends no secret |
| `host_fetches` | 16 | a larger value, or `null`; 0 turns fetches off |
| `host_refusals_audited` | 4 | a larger value, or `null` |

Each is reported at check-in (`station.accounts.host_fetch_bytes = 2097152 (default: 1048576)`).

`env = "VAR"` puts the value (or directory) in another variable, which no provider applies; a handler other than
`claude` or `codex` needs it for `config-dir`. Each account's secret is an ordinary loadout
secret: it is leased from the same provider, never written to the Registry, the safe house or
the timeline. A `green_ink` secret cannot back an account: the load fails, since a pool hands
its accounts to every Run that draws them while a green ink credential is only for a step
a person approved.

- **Who may draw from a pool**: its `handler` must be the Agent's, its `operations` must admit
  the Operation, and the Operation's `pools` (default: every pool) must name it. An Agent may
  pin one with `pool = "<id>"`. An Agent whose handler has pools, none of which may be used,
  does not start, and the reason names each pool and why; an Agent whose handler has no pool
  keeps its loadout alone. `named_only = true` on a pool keeps it from every Agent and route
  that does not name it, so a pool of one source is not drawn by every other Agent of its
  handler.
- **What is in no Operation** (M and the Stations' own charges) draws only from a pool open to every
  Operation, or from one that says `outside_operations = true`. The board and the rights to manage
  such a pool stay those of the Operations it names.
- **One account per Run**: the Station removes every provider credential variable from the
  Run's environment (the secret variables Claude Code's and Codex's account providers list, such as
  `CLAUDE_CODE_OAUTH_TOKEN`, `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`, `OPENAI_API_KEY`,
  `CODEX_API_KEY` and `CODEX_ACCESS_TOKEN`, the directories their logins are kept in,
  `CLAUDE_CONFIG_DIR` and `CODEX_HOME`, and every account's `env`), then claims an account in the
  Registry and hands its credential over, after the Agent's loadout secrets so none can stand in
  for it. The provider hands it over: it clears every variable it knows, endpoints included, and the
  Station puts back the ones that are not secrets that the Agent's environment had (`ANTHROPIC_BASE_URL`,
  `OPENAI_BASE_URL`, a cloud switch, a region, a profile), as before. A loadout
  secret whose `env` is one of those variables is not issued to a pooled Agent's Run, and
  that is logged. The claim is one Registry write, so two Stations never both
  take the last place of an account, and it takes the place of any claim the Mission held, on
  another account or by another Station: a Run is counted once, also after another Station takes
  it over. A resumed Run keeps its account while it has room, and
  [goes on on another](#a-run-goes-on-on-another-account) when it has none.
- **Balancing**: `headroom` skips accounts that are limited or at `max_concurrent`, then
  takes the one whose most used quota window is lowest (an account whose provider has
  reported nothing counts as half used, the `station` record's `[accounts]
  unknown_use_permille`; a window past its reset counts as unused), then the
  one with fewest Runs, then the least recently used, then the highest priority.
  `round_robin` takes the least recently used and `priority` the highest priority with room.
  `strategy` also takes a list, applied in order, each settling the ties the ones before it left:
  `strategy = ["priority", "headroom"]` is the highest priority and, among equals, the one with
  the most quota left. No strategy is named twice, and `round_robin` stands alone or last.
  Before the strategy comes what is known: an account whose last reading says an allowance for
  every model is used up is not taken before its reset (extra usage bought on top of a plan is
  no allowance), and one that has never been read is taken only when no read one has room.
- **Claims and usage**: a claim is released when the Run ends, fails or is fenced out,
  and lapses with the Station's Run leases when the Station goes dark; the Station renews
  the claims of its Runs, those still being handed over included, at each check-in. A Run whose
  claim lapsed meanwhile (the host slept) is counted again then, past `max_concurrent` if its place
  went to another. In a Registry in a database, claims and limits are judged by the database's
  clock, whatever a Station's own says. A Run a Station re-attaches to after a restart or an adoption keeps the account its
  Run record names, claimed again even past its `max_concurrent` or a limit (`account` /
  `reclaimed` on the timeline). The tokens each Run uses count toward its account's day,
  and the quota windows Claude Code and Codex report are kept per account.
- **Limits**: a limited account is skipped until its reset, but never longer than eight days
  (the `station` record's `[accounts] limit_horizon`), whatever the provider reports. An operator
  with `pool.manage` lifts a limit early with `ai6ctl pools clear-limit POOL ACCOUNT
  --operation <id>` (audited as `pool.limit.clear`). Moneypenny belongs to no Operation, so her
  routes' accounts show in `ai6ctl pools --assistant` (`config.read` on `config:assistant`) while
  they are limited or hold a quota window, and `ai6ctl pools clear-limit POOL ACCOUNT --assistant`
  lifts one (`config.manage`, audited). An account whose provider refused its login (Codex's
  `unauthorized`) is marked as needing a sign-in, not as limited: every claim passes it over, it never
  returns after the fallback wait, and it shows as `sign_in_needed` on the pool board and in a
  `SIGN_IN_NEEDED` section of `ai6ctl pools`; the Mission moves on as for a limit. Sealing or renewing
  the account's login clears it. This is a different mark from `login_needs_person`, below. For Codex,
  `[providers.codex] limit_kinds` (`usage_quota`, `rate_limit`, `credit` and `context_window` by default)
  names the errors that limit an account; an overload (`serverOverloaded`, `flexUnavailable`,
  `policyCapacityUnavailable`) fails the turn once Codex stops retrying and marks no account.
- **Accounts over one login**: accounts that lead to one login, in one pool or in several, share what is the login's.
  Their Runs count together, against the least `max_concurrent` any of them sets (also for one that sets none); a limit on
  one keeps a Run off all of them, and lifting it lifts it for all; and the quota windows reported last through any of them
  are the windows of each. The Registry decides, for every Station that shares it. Two accounts lead to one login when they
  read one secret (one sealed in the Registry on any Station, one read elsewhere as one Station reads it, under whatever
  names) or hand over one `config-dir` on one Station; a key used at two addresses is two logins. Where nothing says that
  two logins are one they count apart: a login kept sealed for each account (`files`, `credentials = "sign-in"`), a
  `harness-login` without `files` and a route's own login, which are whatever the host has, a credential typed into the
  record, and two credentials of one account at the provider. Each account is marked as needing a sign-in by itself. The
  Registry keeps a digest that names the login, never the secret, its name or the directory.
#### A Run goes on on another account

When the account of a Run reaches its limit, the Run goes on, on any account of its pool that
has room: the same Run, not a new one, so what was already said is not lost and paid for again.
This covers a Mission's Run, a charge, and a conversation with Moneypenny, whose next message
takes another account of the same route before it takes another route.

- **With an environment credential** the history is already where the harness looks.
- **With a login** (`harness-login`, `config-dir`, a Codex home) the Station copies that one
  session's record to the new account's directory before the harness resumes it: Claude Code's
  transcript and the folder beside it, or Codex's rollout. No other session's record and no
  login file is copied, on the Station's host and on a Theater alike. A `config-dir` account, or
  a harness with no account files of its own, receives the record in its own directory.
- **When the record cannot be moved** (it is gone, the harness keeps none the Station can find,
  the copy fails, or it is a Codex thread whose commands run in a Theater, which Codex does not
  resume), a new run takes its place with a short hand-off, and the timeline says why
  (`account` / `not_moved`).

Each move is one line on the timeline (`account` / `moved`): from which account, to which and
why. Claude Code and Codex are the harnesses with a record to move.

- **Reported**, and logged at start: a `config-dir` account hands the harness a login kept on
  disk; a Codex login kind writes its login to a `CODEX_HOME` under the Station's state
  directory (mode `0700` on Unix; on Windows it keeps the access list it inherits, logged as
  reported; with `cli_auth_credentials_store = "file"` so it stays there), kept while the
  Mission may resume its thread and removed once the Mission is over, also after its pool is
  gone. Only the directories the Station made there are removed, and nothing while its Mission
  book cannot be read. That home is on the Station, so the harness must run on the Station's
  own host.
- **The board**: each Station records its own view of its accounts when it starts, with the
  Operations of its roster that may draw from each pool; the board shows an account to an
  Operation any Station names. Another Operation's Runs on an account are shown only as a
  count.

Claude Code and Codex each also read a login of the host's user when no credential is
given; pooled Runs always get one. Other variables that point a harness elsewhere
(`ANTHROPIC_BASE_URL`, `CLAUDE_CODE_USE_BEDROCK`, `CLAUDE_CODE_USE_VERTEX`) are left as the
Agent's environment sets them: an Agent that sets them sends its pooled Runs there with
the account's credential.

### Renaming and moving

A pool or an account takes a new name, and an account moves to another pool, in one step:

- `POST /v1/user/pools/{pool}/rename` with `{"to": "<name>"}`.
- `POST /v1/user/pools/{pool}/{account}/rename` with `{"account": "<name>", "pool": "<pool>"}`, each
  left out to stay. The other pool must serve the same handler.

Both take `config.manage` on `config:pool` and are audited (`pool.rename`, `pool.account.rename`). The
sealed login with its Stations, the limit, the standing and the Runs on record move with the name, and
every record that names it is rewritten: an Agent's or a route's `pool`, an Operation's `pools`, the
holds on a route, and a credential the gateway moved out of the pool. A Station takes the new name at
its next check-in, with no new sign-in. An account that reads the secret named like itself is given
that `secret`, so it reads the same one under its new name.

Nothing changes while a Run holds one of the logins (`409`, naming the Run), when the new name is
taken, or when a record would not be accepted. A pool holds at least one account: the last one is not
moved out of a pool an Agent or Operation names.

Removing a pool is refused while a Run holds one of its logins (`422`, naming the Run, also with `force`), and
forgets the logins it had, unless another scope still declares a pool of that name.

## Logins kept in the Registry

A harness that keeps a refreshable login in files can have it sealed in the Registry rather than
copied between hosts, where one host renewing can sign out the others and nothing carries the new
token anywhere. Name the files on a `harness-login` account:

```toml
[pool.grok-free.account.shared]
kind = "harness-login"
files = [".grok/auth.json"]            # relative to a home, none with `..`
max_concurrent = 1                     # see "May it be shared?" below
renew_command = ["grok", "models"]     # default: none, so it is left to its next real use
renew_env = { GROK_AUTH_EARLY_INVALIDATION_SECS = "3600" }
logout_command = ["grok", "logout"]    # default: none, so removing the account only forgets its login
```

- **What the Registry holds.** Ciphertext, one sealed box per Station named, and who is named. A
  dump, a backup, Universal Exports and a person with `pool.read` get nothing, and a Station not
  named cannot open it. A Station that is compromised exposes every login sealed to it, which is
  the limit of this. What is sealed names who it is sealed to, with their keys, so writing a Station
  into a record gives it nothing at the next renewal: another Station is added by one that holds
  the login.
- **A Station's key.** Each Station has a sealing key of its own, `sealing.key` beside its
  `identity.pem`, made at its first start (mode `0600` on Unix; on Windows an access list of its own that allows this user alone).
  Its public half is published in the Registry, signed by the Station's identity, so a person who
  holds the fingerprint `ai6 identity` prints can tell it from one written there by someone else.
  The identity's own key is not used: it signs TLS, may come from a CA, and may be replaced.
- **A Run.** The account is claimed as any other, and only on a Station the login names. The
  login is written under a home the Station makes for the Mission (`HOME`, and `USERPROFILE` on
  Windows), which is why the harness must run on the Station's own host, and a home is removed once
  its Mission is over. A Run's commands can read those files, as they can a login on a shared
  host: a Run that runs commands where that matters still needs a container Theater.
- **What a harness renews comes back.** At every configuration poll and check-in the Station looks
  at each home. A changed login is sealed and written with a revision check, and an older value
  never replaces a newer one: a copy made from a revision since replaced is kept only if it plainly
  ends later. A copy that lost its login is never kept: a harness whose refresh was refused removes
  its file or blanks its tokens, and the Station puts the Registry's copy back; a file reached through
  a link, or past `[registry.limits.accounts] sealed_bytes`, counts as gone. A Station that went
  down with a renewed copy writes it when it returns, under the same check. A login whose files
  name no account is also held to the pool account: for Claude Code the Station reads the account of
  each renewed copy from Claude's OAuth profile with the copy's own token, and keeps the copy only
  when it is the pool account's. A copy of another account, or one the profile refuses, is not kept
  and the previous login is put back. A profile that cannot answer now (a timeout, 429 or 5xx) neither
  keeps nor replaces the copy: it is asked again after `[accounts] login_read_retry` (60 seconds), and
  the home of a finished Mission is kept up to `login_read_keep` (3,600 seconds) before the copy is
  dropped with a warning.
- **Other Stations are told at once.** The Station that sealed a new revision says so on its
  [link](identity.md#the-link-to-universal-exports), and Universal Exports passes it to every other
  Station that holds the login and is linked; each opens the revision and writes it over its Runs' files
  in place, each file replaced whole. A Station with no link finds it at its next poll.
- **The renewal round.** At `[accounts] renew_every` the Headquarters Station looks at each login
  whose end is within `renew_within`, or, where its files do not say when it ends, that has not
  been renewed for `renew_after`. It grants one Station the renewal lease (itself when the login
  names it, else a named Station), one Registry write that fails while another lease is good. Only
  the holder renews it in a throwaway home, for at most `renew_timeout` and never past
  its lease (`renew_lease`): by `renew_command`, or, for a Claude Code login (`files` names
  `.claude/.credentials.json`) or a Codex login (`.codex/auth.json`), by that harness's account
  provider, which knows how it renews with no model turn and when it has lost the login, so those
  two take no `renew_command` or `renew_env`. Only the files decide how it went, since a refused CLI
  may exit with success. A failure waits `renew_backoff`, doubled each time up to `renew_backoff_max`, and
  `renew_attempts` of them mark the account as needing a person: audited
  (`pool.login.needs_person`), on the timeline of each Operation that may draw it (`account`,
  `needs_person`), and on the board. Its Runs then go to the next account or route. All of this
  is in the Registry, so the next Headquarters Station carries on where this one stopped. With no
  `renew_command` (and not a Claude Code or Codex login), a login is left to its next real use and a
  person is told it may lapse.
- **The board.** `pool.read` shows the Stations named, when the login ends, when it was last
  renewed and how that ended, who holds its lease and until when, the changes waiting for a Station
  that holds the login, and why a person is needed: never the login.
- **A Run whose token was refused** fails with a line naming the renewal under it, and a resume
  takes the current login.

The value of a login reaches no record, log, error or response, and what a renewal command prints is
never read.

### Adding a login, and which Stations hold it

The files an account names in `files` are the only ones read, so no command hard-codes where a CLI
keeps its login. On a host where the CLI is signed in:

```bash
ai6 pools add-login grok-free shared --handler acp           # from this user's home
ai6 pools add-login grok-free shared --handler acp --from /srv/login-home --station host-a --station host-b
```

- `add-login` reads those files from `--from` (default: the user's home), seals them to the Stations
  named with `--station` (default: every Station that holds a certificate, see below)
  and records an audit event (`pool.login.add`) first: a refused audit refuses the command. It takes
  nothing from the host, never prints a file, and refuses an account that already holds a login
  unless `--replace` (`pool.login.replace`). `--handler` must be the handler the pool serves, so a
  login is not sealed under the wrong account. Every Station named must hold a Station certificate
  (`ai6 secret-trust certify-station`), unless `sealing.trust` sets `uncertified_stations`; existing
  sealed logins stay readable and renewable under the keys already sealed inside them, and
  `add-login --replace` re-seals to each Station's certified key.
- **Every Station, or named ones.** A login added with no `--station` is for every Station that holds a
  Station certificate, and is kept as that choice, not as a list of names: one certified later is sealed to
  by a Station that holds the login, by itself, and one whose certificate is withdrawn is left out from the
  next revision on. A Station with no certificate gets nothing. An account that names its Stations keeps
  them, also under `--replace` with no `--station`; `ai6 pools add-station POOL ACCOUNT --every` opens one
  to every Station, and naming Stations again narrows it.
- `ai6 pools add-station POOL ACCOUNT STATION` and `ai6 pools remove-station POOL ACCOUNT STATION`
  change which Stations may hold it, on a host whose Station already holds it (sealing needs its key,
  and the added Station needs a Station certificate unless `uncertified_stations` is set).
  Removing a Station drops its sealed copy from the next revision on; what it already opened stays with
  it, so replace a login that Station should no longer have (`add-login --replace`). The last Station
  cannot be removed. Audited as `pool.login.station.add` and `pool.login.station.remove`.
- `ai6 pools remove-login POOL ACCOUNT` forgets the login: the sealed value and everything the
  Registry kept of its state. It is still signed in at its provider. With `--sign-out` the account's
  `logout_command` runs first, on a Station that holds the login, in a throwaway home; the login is
  forgotten only when that ends with success, and an account with no `logout_command` is refused with
  nothing changed. Audited (`pool.login.sign_out`, `pool.login.forget`).
- `ai6 pools list` shows, per account, the Stations named, when the login ends, its last renewal, the
  lease holder and what waits.

The same three changes are made from `ai6ctl` and Outer Office, which hold no key: they go through
Universal Exports, need `pool.manage` on an Operation that may draw the account, and are audited
(`pool.login.station.add`, `pool.login.station.remove`, `pool.login.sign_out` or `pool.login.forget`)
before anything is recorded.

```bash
ai6ctl pools add-station grok-free shared host-b --operation G
ai6ctl pools remove-station grok-free shared host-b --operation G
ai6ctl pools remove-login grok-free shared --operation G --sign-out
```

Forgetting without signing out happens at once (`204`). A new Station, a removed Station and a sign-out
need a Station that holds the login, so they are recorded on the login (`202`, shown on the board as
waiting) and a Station that holds it makes them at its next check-in, auditing each as it does
(`pool.login.station.added` and the like, by the Station). A request nothing can ever make (a Station
with no certificate or sealing key, the last Station, a sign-out that failed) is cleared with its reason as the
login's last result.

### Credentials from a sign-in

An account of a kind an account provider defines can take its credentials from the provider's own sign-in:

```toml
[pool.fleet.account.proxy]
kind = "litellm"                       # or "openwebui"
credentials = "sign-in"                # the default is "secret"
[pool.fleet.account.proxy.settings]
base_url = "https://llm.example"
```

```bash
ai6 pools sign-in fleet proxy                              # the first method the provider offers
ai6 pools sign-in fleet proxy --method openwebui-ldap --station host-a --station host-b
ai6 pools sign-in fleet proxy --replace                    # sign in again
```

- **The relay.** The command runs the provider's sign-in on this host and relays its steps to the person at the
  terminal: what it says goes to standard error, a page it asks to open is printed (LiteLLM's SSO redirects to a loopback
  address, so the browser must be on this host), and a form it asks is answered a line per field on standard input. A
  secret field (an Open WebUI password) is read with the terminal's echo off where the platform lets it, and travels as
  a secret of the answer, never as a value; pipe it on standard input to keep it off any screen. `--input NAME=VALUE`
  sets what the method asks first (the account's own settings fill the rest); it takes only the names the method lists
  and never a secret, both refused before anything runs, and **the value shows in shell history and in the process
  list**, so a secret is typed at the prompt and nowhere else. The person closing the input, or
  `[accounts] sign_in_timeout` passing, ends it as cancelled.
- **Plain `http`.** An address that is `http` and not this computer's is refused before the sign-in runs: what is typed
  and made there would cross the network in the clear. `--allow-plain-http` lets it through, says so on the terminal
  and is audited (`pool.sign_in.plain_http`) before the sign-in starts.
- **A script is never asked.** An account provider a source serves (a script) is handed no sign-in and no sealed
  credential: `ai6 pools sign-in` and the renewal refuse it. A provider this program links in, or a library the host
  loaded, is the only kind that is.
- **The address.** `base_url` is what a harness is given, as written. LiteLLM's is the proxy's root
  (`https://llm.example`). Open WebUI serves both APIs under `/api`, so write `https://chat.example/api`: the provider
  accepts the server's bare address too and keeps it as its `/api`, and when it keeps an address another way than the
  record writes it the command says what to write.
- **What the Registry holds.** What the sign-in made (LiteLLM's key with the refresh token and client that renew it, an Open WebUI
  key or session) is one sealed file, `sign-in.json`, of the account's login: sealed to the Stations named (default:
  every Station that holds a certificate; with `--replace`, whoever may hold it now), added to and removed from like a harness login, audited
  before it is made with the Stations it seals to (`pool.sign_in.add`, `pool.sign_in.replace`), and never printed,
  logged or shown by any read of the account. Without `--replace` it is sealed only where nothing is, so a sign-in made
  since is never overwritten; `ai6 pools add-login` refuses such an account and names `sign-in`. It is sealed with the
  address the provider kept at sign-in, and **the credentials go to that origin and to no other**: a Run, a usage or models
  read and a renewal all refuse, naming `ai6 pools sign-in POOL ACCOUNT --replace`, when the record's `base_url` is
  another scheme, host or port than the sealed one (the path is the provider's to complete), so a changed record
  cannot make a key or a refresh token travel to a server that never signed anyone in. A Run is given only the one
  credential its harness's slot takes (the key, as `ANTHROPIC_API_KEY` or an OpenAI key); the refresh token and client
  go to nothing but the provider.
- **Renewal.** The Headquarters Station's round leases each account's renewal to a Station that holds it, as for a
  harness login, and that Station asks the account's provider to renew (LiteLLM: the refresh grant, which rotates the
  refresh token). The new credentials are sealed under a revision check, and a conflict is settled by the credentials, never
  by when they end: when the credentials now held are the ones the renewal started from, only who may hold them changed
  (a Station added or removed), and its answer replaces them at the revision they are at, so the rotated refresh token is
  kept; otherwise someone signed in anew, and the renewal is dropped. One that lost or blanked what the old copy had, or
  ends sooner, is not kept either. The provider is asked on a thread of its own and its answer is dropped when it comes
  after the lease. A refresh token the provider refuses (it says the login is gone), or an address that changed, marks the
  account as needing a person at once. A provider that cannot renew its kind (Open WebUI's session, which ends in the time the
  server says) is told to a person as a login that may lapse; sign in again with `--replace`. A Run that started on a key
  the renewal since replaced keeps its own until it ends.
- **A Station that cannot open it** (it holds no sealing key, or the credentials are not sealed to it) refuses the Run
  with a reason that names the account and the command, and no value.

### Adding an account from your screen

A person who holds `pool.manage` can add an account without a shell on any host. The sign-in runs on a Station, and
its steps come to the person's screen. In Outer Office it is **Add account** on the Accounts page:

1. Choose the service and the way to sign in, among those the Stations you may use offer now.
2. Open the page it shows and confirm the code there, or paste the code or key it asks for.
3. When the service accepts it, the pool and the account are there and every Station can use the login.

Everything else has a default: the account's name and pool (made from the service), the Operations a new pool is open to (the
one you started from, else those you manage the pools of), the Stations that may hold the login (every certified one) and
how many Runs may use it at once (no limit of its own). Outer Office keeps these under **More**, and offers there only the
pools you may add to.

- **What it takes.** `pool.manage` on every Operation the pool is open to, for a new account and for signing in
  again; a pool open to all of them takes it everywhere. A key you type is kept as a secret, so it also takes
  `config.manage` on `config:secrets` and `config:secret`. The rights are looked at again while the sign-in runs, and one that
  is gone ends it.
- **Your connection may drop.** The sign-in goes on at the Station and any gateway shows it to you again, and to nobody
  else. It ends when you have been away longer than `[unex.account_sign_ins] away` (300 seconds), when you cancel it, or
  after the Station's `[accounts] sign_in_timeout` (900 seconds).
- **Only a success is kept.** The login is sealed and the account recorded in one step. Any other end leaves no account,
  pool, home or login; one account has one sign-in at a time.
- **Signing in again** to an account that needs a person replaces its login, with the account's own settings, and changes nothing
  else.
- **Which ways are offered.** Those that can be done from another machine. One that needs a browser on the Station's own
  host says so and is done there with `ai6 pools sign-in`.
- **What is recorded.** `pool.sign_in.start`, then `pool.sign_in.done`, `.failed` or `.cancelled`, with who, which service and
  which account; a refused record refuses the start. What you type and what the login holds are in no log, record,
  answer or error.

From a terminal it is `ai6ctl pools login`, with the same steps, rights and defaults:

```bash
ai6ctl pools login                                  # the services, and why one cannot be used now
ai6ctl pools login "Claude Code"                    # shows the page to open and asks for the code
ai6ctl pools login codex --pool team --account work --station host-a --operation G
ai6ctl pools login codex --again --pool team --account work
```

What you type for a secret is not shown. Ctrl+C cancels the sign-in at its Station. Without a terminal the command names what
it would have asked and cancels; `--input NAME=VALUE` answers what is no secret, and `--secret-stdin` takes each secret from a
line of standard input. `--json` prints each step as a line of JSON and asks nothing. `--open` also opens the page in this
machine's browser.

`ai6ctl pools rename`, `move` and `remove` are what the menus of the Accounts page do with a pool and its accounts.

Clients read `GET /v1/user/sign-in/services` and hold `GET /v1/socket/sign-in`
([messages](https://github.com/Boriken-Dev/ai6/blob/main/crates/universal-exports/AGENTS.md)).

### Needs a person

A login that cannot be renewed any more is marked as needing a person: `renew_attempts` renewals
failed in a row, or the account is declared to keep a login and none was ever added or it was forgotten.
Its Runs go to the next account or route. Nothing renews it; a person signs in again
[from their screen](#adding-an-account-from-your-screen) (**Sign in again** beside the account), or signs the CLI in again on a host and runs

```bash
ai6 pools add-login POOL ACCOUNT --handler H --replace
```

which clears the mark. The state is shown on the Accounts page of Outer Office, with **Sign in again** where you may
and that command where you may not, and in `ai6ctl pools`, and it is an item (`login_needs_person`) of the summary of what needs a person
(`GET /v1/user/attention`, the Overview page, and Moneypenny's `attention` tool), read per Operation with
`pool.read`, once per account however many Operations may draw it.

**May it be shared?** `max_concurrent` keeps its meaning: several Runs may share a login, across
Stations. Whether that is safe depends on the CLI and on its provider. What each measured CLI does is
below; nothing here was run against a real login, and whether a provider rotates a refresh token and
whether an old access token stays good after a renewal are unmeasured for all of them. Until they are,
set `max_concurrent = 1` for a login whose provider may rotate; a person may set more, which is reported.

| CLI, version | Files | Moved by | Renews with no model turn | Refused refresh | A running harness |
| --- | --- | --- | --- | --- | --- |
| Claude Code 2.1.318 | `.claude/.credentials.json` (macOS: Keychain) | `CLAUDE_CONFIG_DIR`, `HOME` | `claude auth status`, within 5 minutes of its end only | blanks the tokens | reloads when the file changes, and from disk on a 401 |
| Codex 0.164.0 | `.codex/auth.json` with `cli_auth_credentials_store = "file"` | `CODEX_HOME`, `HOME` | `codex app-server`, asked `account/read` with `refreshToken: true` while its input stays open; `codex login status` does not | leaves the file | reloads from disk on a 401, then refreshes |
| Grok 1.0.70 | `.grok/auth.json` | `GROK_HOME`, `HOME` | `grok models`, within `GROK_AUTH_EARLY_INVALIDATION_SECS` (300) of its end; keep that below a new token's life, or one command refreshes several times | removes the file, and still exits 0 | keeps its token in memory, takes a rewritten file after a 401 |
| Antigravity CLI 1.4.12 | `.gemini/antigravity-cli/antigravity-oauth-token` | `HOME` | unmeasured: `agy models` exists | unmeasured | unmeasured |

## Routes

An Agent can reach its model several ways: a handler, what that source calls the model, and where
its accounts come from. List them in place of `handler`, and the Station balances between them:

```toml
[agent.007]
roles = ["case-officer"]
effort = "high"
balance = "headroom"            # or "round_robin" or "priority", or several in order, as a pool's `strategy`

[[agent.007.route]]
handler = "claude"
model = "claude-opus-5-5"
pool = "claude-team"

[[agent.007.route]]
handler = "claude"
model = "anthropic/claude-opus-5-5"   # what this source calls it
env = { ANTHROPIC_BASE_URL = "https://llm.example" }
secrets = ["litellm"]           # [secret.litellm], with env = "ANTHROPIC_AUTH_TOKEN"
priority = 1

[[agent.007.route]]
handler = "codex"
model = "gpt-6.1-sol"
pool = "codex-team"
```

`handler` is required on a route. `model`, `effort`, `handler_settings` and `pool` it leaves out it
takes from the Agent; `env` goes over the Agent's. An Agent with `handler` and no routes is one
route, and both together are refused, as are two routes with the same handler, model and pool, since
those names tell routes apart. With `extends`, what a record sets replaces the other form of what it
extends.

To spread an Agent over several models of one handler, list them in `models` instead:
`handler = "claude"` with `models = ["opus", "sonnet"]` is one route per model, with the Agent's
`effort`, `handler_settings` and `pool`. A Run takes the model whose account has the most quota
left, as `balance` says, and a quota window that names models counts only for those. One model is
the plain `model`; `models` needs a `handler` and is refused beside routes.

Agents of equal `priority` share Missions the same way: the one whose next Run's account has the
most quota left is placed first, and Agents with the same quota take turns, the one used longest
ago first. An account that reports no use counts as `[accounts] unknown_use_permille`, half used by
default, here as in a pool. `[placement] spread = false` in the `station` record leaves them in codename order.

Identity stays the Agent's: its codename, roles, clearance, tags and Cables do not change with the
route. An Agent is a role, and its routes may be different models of different makers: list the ones
good enough for its work, and a Run takes one that has usage left.

- **Which routes count**: a route counts when its handler is available on this Station, it can hold
  the Run's clearance (the `acp` handler cannot hold `desk` without `unconfined_desk`), what it
  names is configured, and its account source has room. Pools follow the rules above, on the
  route's handler and `pool`. The Station and placement take an Agent while any of its routes can
  run.
- **Balancing**: `headroom` compares routes by their best account, by the numbers pools keep; a
  route with no reported use counts as `[accounts] unknown_use_permille`. Then fewest Runs, the
  least recently used, the highest `priority`, and the order listed. `round_robin` takes the least
  recently used, and `priority` the highest priority with room, then the order listed. The default
  is `headroom`, and a list applies in order as a pool's `strategy` does.
- **A route's cap**: `token_cap` is the most tokens one request to the route may hold, for a route
  whose gateway refuses more (an error such as `Current cap is 300000 tokens`). Nothing is checked
  against it when a request is sent; it is what the Station's compaction measures a conversation
  against. The models listing (in `ai6ctl` too) and the app's Models page show it beside the
  route. A harness that reports such a refusal fails the turn with the gateway's words instead of
  retrying it.
- **A route that trains on its input**: `trains_on_input = true` marks a route whose source may
  train on what it is sent, a free tier for one. A route so marked is passed over, and says why,
  for a Run of an Operation with `private = true` and for a Run that carries an overlay that is
  private, whether its loadout or its Operation issues it, or an overlay one of those `requires` does;
  an Agent with only marked routes waits with those reasons. The choice reads the `requires` of
  what the Station already holds, and a Run is checked again against everything it is issued once
  its overlays are fetched: a private one ends the start, naming it. Moneypenny's conversations are
  kept off such a route by `[assistant] conversations_private`. Unmark the route, the Operation or the
  overlay to lift it.
- **A route's model check**: a gateway or a host may list models it has not loaded (a GPU that
  keeps one at a time), and a Run sent there fails at its first turn. A route may name how the
  Station learns the model is there, `model_check = "models"`, `"readiness"` or `"completion"`:
  `models` asks the gateway's `/v1/models` and wants the route's model in it (any 2xx answer when
  the route names none), `readiness` asks `/health/readiness` for a 2xx, and `completion` has the
  route's handler ask the model one short line, for a host whose list names models it holds no
  more than it has loaded (it spends one short model turn per check, through the handler like any
  model turn, and a handler that cannot ask counts as the model being missing; the `claude` handler
  can). The gateway is the route's `ANTHROPIC_BASE_URL` or `OPENAI_BASE_URL`, and the key is the
  route's own secret (`ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_API_KEY` or `OPENAI_API_KEY`), leased for
  the check alone and sent only as the bearer token to that gateway; a CA file in the route's
  `SSL_CERT_FILE` or `NODE_EXTRA_CA_CERTS` is trusted for it. A route whose check fails, does not
  answer within `[accounts] model_probe_timeout`, or cannot run counts as having no room, with the
  reason (`its model is not available: the gateway lists no model "x"`), so the next route, or
  the next qualified Agent, takes the work; it counts again once a check passes. A route that
  names no check is taken as available, as before. No reason or log line carries the key or what
  the other end said. An answer stands for `[roster.model_check] every` seconds, whether the model
  was there or not (60 by default, edited like the rest of the `roster` record; 0 asks at every
  weighing of the route, and there is no least value). A longer `every` is reported,
  since a model that left is trusted for that long.
- **A route with no pool** has one account of its own that hands over nothing, kept in the Registry
  under a `route-…` ID and labelled with the Agent, handler and model. So every Station sees its
  limit, its Runs count and the board shows it as `harness-login`. A Claude Code or Codex route with no
  account and no `secrets`, on the Station's own host, runs on the login its harness keeps for the Station's
  user (`~/.claude/.credentials.json`, `~/.codex/auth.json`) when that file exists, which a person's own use
  of the same login shares. The policy in force judges it as the moment fact `facts.route.ambient_login`,
  which names the Agent, the route and the file: the shipped `default` reports it in the Station's log and
  the Run starts, as before; a policy that refuses it (`on_unmet = "refuse"`, written as a `policies` record
  layer) fails the start naming the file. A route that holds a key of its own, or an account of a pool, is
  not judged. The login of a harness on another Theater is that Theater's own ambient credential, which its
  probe reports.
- **Its `env`** is values anyone who reads the roster can read: a credential's variable or AI6's own
  is refused at load. Exposure does not take them away, and a review keeps them.
- **Its `secrets`** are `[secret.<name>]` records of the configuration provider, leased per Run and
  handed to the harness as any loadout secret, and issued whatever the Run has read, since the
  harness reaches its model with them. A file of `[secret.<name>]` tables and no loadout or pool is
  acceptable. A secret that is not configured, or a green ink one, rules the route out. A variable
  a pool account also supplies is left to the account.
- **All limited**: the Mission waits, and its `waiting` reason names each route and why. A brief
  waits only when no route has room on any handler the deciding Station can judge: which Station
  runs it, and so which handlers it has, is decided later.
- **A Run keeps its route.** A resume stays on it, since history belongs to the harness and the
  source. Without room there, a resume moves only to a route of the same handler whose accounts
  [carry the history](#a-run-goes-on-on-another-account), from an account that does; otherwise it
  is a new run on another route, and the Agent is told, as a limit moves work. A running harness
  is never moved.
- **`on_limit`**: `rotate` (the default) moves a limited Run by the rule above; `wait` parks it
  and `backup` hands it to the next Agent, whatever other routes it has.
- **What is shown**: the Run record's `launch` names the handler, model and pool, and its
  `account` the account. So do the board's runs, `ai6ctl mission` and the Mission page. The
  timeline has `route` / `chosen` and `route` / `moved`, and the Agents page and `ai6ctl agents` list
  each route.
- **A review** is issued no credential, so a route that needs one is not chosen for it, and an
  Operation's own `agents` file may not change a reviewer's routes.
- **A clearance raise** is signed for what occupies the codename: with routes, every model they
  name. Changing them ends the raise.

[Moneypenny](assistant.md#routes-and-quota) takes routes too.

How long the answer to a route's `model_check` stands is set in the `[roster.model_check]`
table of the `roster` record:

<!-- schema:record.roster.model_check:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `every` | 60 | **Keep a model check's answer for.** Seconds an answer to a route's model check stands, whether the model was there or not. 0 asks at every weighing of the route, and there is no least value; with a larger one a model that left is trusted for that long. |
<!-- schema:record.roster.model_check:end -->

## Reading usage again

A handler says what its harness reports of an account's usage (`AgentHandler::usage_support`) and, when the
harness can be asked between turns, reads it (`AgentHandler::usage`): the account's **buckets**, each with the
models it covers, how much is used and when it refills, as `coqui-acp`'s usage model spells them.

| Handler | Reports | Read |
| --- | --- | --- |
| `claude` | the running spend of a process and each window of a `rate_limit_event` | from a turn's events (`needs_turn`); the plan windows also through the account provider, below |
| `codex` | each request's tokens and the account's rate-limit windows | `account/rateLimits/read` through an app server started for the read; no thread, no turn; also through the account provider, below |
| `antigravity` | each model call's tokens, and the quota agy serves on a loopback port | from the agy of a running Run of the same home, else through a private `agy acp` with an empty run, ended after the read (`usage_wait_ms`) |
| `acp` | a refusal read as a limit (`limit_phrases`, default the shared words) | only from a turn (`needs_turn`) |

For a Claude Code or Codex account the Station asks the harness's **account provider** first
(`account_usage::read_limits` of `coqui-acp-claude` and `coqui-acp-codex`): one request, with the account's own
credential, to the provider's own endpoint (Claude's OAuth API, the ChatGPT backend), with no program started and no
model turn. That gives a Claude account its plan windows (`five_hour`, `seven_day`, a window per model) although
Claude Code reports them only inside a turn. The credential leaves the Station only in that request, to that
endpoint; an answer or an error names none. An account the provider has no limits for (a Console login, an API key
with no rate-limit headers) is not read; one it cannot be asked about from here (a Codex key saved in a home the
harness keeps) is read by the handler as the table says. Another handler, `antigravity` and `acp`, is read by the
handler alone.

A Station reads an account on a timer and when something asks:

- **The timer**: every account a Station holds is read once every `[roster.usage] every` seconds (900;
  0 never), by one of the Stations that hold it, one account at each beat so they are spread out. Only
  what can be read between turns is read: it starts no model turn. A login the service refuses there is
  renewed at once if it can be, else marked as [needing a person](#needs-a-person); a service that does
  not answer is no refusal, marks nothing and is tried again at the next round.
- **A person**: `ai6ctl pools usage POOL ACCOUNT --operation <id>`, the **Read usage now** button of Outer
  Office's Accounts page, or `POST /v1/user/operations/{id}/pools/{pool}/{account}/usage` (`pool.read`).
  The gateway reaches no Station, so the ask is a record in the Registry that a Station holding the account
  answers at its next beat; the call returns the account's board entry once one has (`200`), or `202` when
  none has within 20 seconds. The board shows the last ask, `usage_read`: when, and `read`, `reading from 5s
  ago` or `not read: why`.
- **An Agent**: every Run that draws on a pool account has `check_quota` on its AI6 MCP server, which reads its
  own account and answers its pool, its windows (how much is used, when each resets, the models it covers) and
  how the reading went. It names no account and carries no credential, and it starts no work.
- **An event**: a Run about to be given an account of a pool, and a Mission about to choose a route, read the
  accounts the choice may fall on first, so it is made on what the providers say now; a Run that ends at a
  provider limit reads its account, which keeps a reset the provider moved later and lifts nothing; and a
  renewed login reads its account.

A reading is kept for `keep` seconds on the `usage` table of the `roster` record (`[roster.usage]`, edited
like the rest of it through Universal Exports, `ai6ctl` and Outer Office's Roster settings, applied at the next
ask; 60, 0 reads at every ask), and one reading is made at a time per account, so a burst of asks, from
whatever started them, reaches the provider once. What is read goes to the account's quota in the Registry as
the quota a Run reports does, which the route chooser and the claim read. For an account the Registry holds
limited, a reading that finds no bucket covering the waiting Missions' models used up frees the account and
resumes them (not after a limit a Run just hit); one that shows the reset later keeps the account out and re-parks them to the new time. The Missions
waiting on an account are the parked ones whose record names it (`parked_on`: the account and the model they
need, none for a routed Agent), so a restarted Station, or one that finds the limit lifted by another
Station's read, resumes them. A handler that learns its usage only during a turn, for an account its harness's provider cannot read, is never read: its account
waits for the time the limit stated. The board shows each window with the models it covers and when it was
read (`ai6ctl pools`, column `READ_UNIX`, and the Accounts page).

The `[roster.usage]` table:

<!-- schema:record.roster.usage:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `keep` | 60 | **Keep a reading of an account's usage for.** Seconds a reading of an account's usage stands: a request for the same account within it is answered from the reading, so a burst of asks reaches the provider once. 0 reads at every ask. |
| `every` | 900 | **Check each account's usage every.** Seconds between the timed readings of each account a Station holds, by one Station for each account: it frees an account whose allowance is back and finds a login the service no longer takes. An account that can only be read during a turn is left out. 0 reads none on a timer. |
<!-- schema:record.roster.usage:end -->

## What a Run can start with

A route names a model, and may name an effort or mode, by what its source calls them, so a person
needs to know what a source offers. Each Station asks its handlers, through
`AgentHandler::start_options`, what a Run on the account behind an environment can start with, with
**no model turn**: for each pool account (its credential leased as a Run's is, no account claimed,
the lease revoked as soon as the answer is in) and for each route no pool serves (its `env` and
`secrets`). It looks again every `[accounts] models_every` seconds (3600; 0 never on its own) and
reports the answers at check-in. A look runs on its own thread, never on the check-in beat, so slow
handlers cannot make the Station look dark; it asks `[accounts] model_probes` handlers at once (4;
`null` all at once, 0 none) and waits `model_probe_timeout` seconds for each (20; `null` as long as
it takes). One that takes longer keeps what the last look found for its account or route, or is
unknown and says so.

Every part of the answer — `models`, `efforts`, `modes`, `config` (other options with their values)
and `sessions` (the harness's own sessions a Run may resume, with `incomplete` when the list stops
short) — is one of three outcomes: **known** with its values, **unknown** with the reason it could
not say, or **not supported** declared by the handler when its harness has no such question. A
missing report is never read as not supported. `ai6ctl models`, the Pools page (`roster.read`) and
a model's **More settings** on the Agent form in Outer Office show each part's outcome; typing a
model or effort by hand there stays possible beside an unknown list.

- **Claude Code** answers an `initialize` control request with the models its login can pick and
  the efforts each model takes (the five `--effort` values where a model supports effort), its five
  modes, and `not_supported` for other options and sessions. The model list follows the kind of
  login in the environment (an API key, a subscription, a gateway), not a check of the account's
  standing, and a gateway's own model names are not in it.
- **Codex** answers `model/list` (models and their `reasoningEffort` values) and `thread/list`
  (sessions, or `unknown` naming its Codex version when the installed CLI does not answer it) from
  the app server, its five modes, and `not_supported` for other options. With no login, `model/list`
  answers from its shipped catalog.
- **ACP** (`acp`) asks the agent before any session and passes each of the agent's three outcomes
  through, bounded by its `describe_*` settings; an agent that does not advertise a question
  remains `not_supported`.
- **Antigravity CLI** answers **unknown** in every part with why until its `agy acp` describe is
  measured.
- A discovered option is an offer: it makes no route, and no Agent uses it until a person or an
  approved proposal writes the route. No credential is ever part of an answer.
