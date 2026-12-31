---
kind: tradecraft
topics: [certificate, root, trust, station, gateway, secret]
summary: Setting up certificate trust between Stations and Universal Exports, in order, and renewing it.
---

# Certificate trust across a fleet

One root key that you keep lets Stations and Universal Exports trust each other: each Station
proves itself to the gateway with a certificate the root signed, and
[secrets](credentials.md#logins-kept-in-the-registry) are sealed only to the keys such certificates
name. This page sets that up in order, on a deployment that has none of it yet or one that runs
already. A refusal about certificates names this page and the step to do.

Three places hold keys. Only public keys and certificates travel between them, and you carry them
yourself, over a channel you trust: any Station can write the Registry, so what is in it proves
nothing by itself.

| Where | What it keeps |
| --- | --- |
| A certifying host, where no Station and no gateway runs | the root's private key |
| The gateway's host | the gateway's key and certificate, and its trust file |
| Each Station's host | the Station's own keys, its certificate and its trust file |

The examples use two Stations, `hq-1` and `hq-2`, whose identity directory is `/var/lib/ai6`, and a
gateway that keeps these files in `/var/lib/unex/trust`, a directory you make first and give to the
gateway's user. `ROOT`, `M_KEY` and the like stand for the keys the commands print.

## Before you start

- Every Station and every gateway runs the same release. In a running deployment upgrade the gateway
  first: an older one does not read a Station's proof.
- Each Station has been started once, so that it has an ID and a state directory. Its **identity
  directory** is `[station.identity] dir`, else `[station] state_dir`, else the platform's state
  directory ([Configuration](configuration.md#what-it-holds)).
- On a Station's host, run each command as the user the Station runs as, or as `root`, with
  `--config` naming the Station's `ai6.cfg` where the command takes it.

<a id="step-1"></a>
## 1. Make the root key

On the certifying host:

```sh
ai6 secret-trust keygen --out root.key
```

It writes the private key to a new file that only you can read and prints the public key,
`ed25519:HEX`: `ROOT` below. Keep `root.key` on this host, and a backup of it somewhere as safe.
No Station and no gateway ever needs it.

<a id="step-2"></a>
## 2. Certify the keys of M and the gateway

M signs the records of the keys secrets are sealed under. The gateway signs requests for secret
values and certifies the devices of the people who answer an Agent's request for a secret.

M's key can be made on the certifying host:

```sh
ai6 secret-trust keygen --out m.key
ai6 secret-trust certify --root root.key --subject m --key M_KEY \
  --purpose scope-key-records --purpose secret-requests --purpose station-sealing \
  --serial 1 --days 90 > m.cert
```

Make the gateway's key on the gateway's host, so that its private half never leaves it:

```sh
ai6 secret-trust keygen --out /var/lib/unex/trust/gateway.key
```

Carry the printed public key to the certifying host and sign it there:

```sh
ai6 secret-trust certify --root root.key --subject gateway --key GATEWAY_KEY \
  --purpose secret-requests --purpose secret-frontends \
  --serial 1 --days 90 > gateway.key.cert
```

Carry `gateway.key.cert` back and leave it beside `gateway.key`: the certificate of the key in
`FILE` is read from `FILE.cert`. Both files must be readable by the gateway's user. A gateway that
also grants [Bohío nodes](bohio-node.md) needs `--purpose host-grants` too.

**A second gateway on the same Registry uses the same key and certificate.** Copy `gateway.key` and
`gateway.key.cert` to its host over a trusted channel, readable by its gateway's user alone, and do
step 4 there too. Never certify a second key as `gateway`: a Station takes one key for the gateway,
so it refuses the requests signed with the other, and a higher serial for the second ends the first.
[Several gateways](credentials.md#secret-providers) says what else they share.

<a id="step-3"></a>
## 3. Pin the root on each Station

On each Station's host:

```sh
ai6 secret-trust pin --out /var/lib/ai6/sealing.trust --root ROOT
```

`sealing.trust` in the identity directory is the Station's own file, never a Registry record, so a
Registry writer cannot change it. It is not text to edit: `pin` writes the whole file, so give
every option each time (`--root` repeats). `--unsigned` is the reported choice that accepts
everything unsigned instead, and a Station that pins no root refuses every sealed record.

<a id="step-4"></a>
## 4. Give the gateway its trust file

On the gateway's host:

```sh
ai6 secret-trust pin --out /var/lib/unex/trust/gateway.trust --root ROOT
```

and set these in the gateway's environment:

| Variable | Value |
| --- | --- |
| `AI6_EXPORTS_SECRET_TRUST` | `/var/lib/unex/trust/gateway.trust` |
| `AI6_EXPORTS_SECRET_REQUESTER` | `/var/lib/unex/trust/gateway.key` |

The gateway keeps the revocations it has read in `sealing.revoked` beside the trust file, so its
user must be able to write that directory.

A gateway that pins a root refuses the
[shared Station token](identity.md#how-a-station-proves-itself-to-universal-exports). **Where
Stations already publish with that token**, also set `AI6_EXPORTS_SHARED_STATION_TOKEN=on` here,
so that they keep working until step 6. A gateway that already pins a root refuses the token under
`auto` as soon as it is upgraded, so set it before the upgrade. The gateway reports the setting.

`ai6ctl login --first-start` presents that same token, so a gateway that refuses it gives no
first-start sign-in, and says so. Sign in with a password instead: run `ai6ctl login --name NAME` on
the gateway's host, NAME being the account that runs the gateway, with that account's password there
(`sudo passwd NAME` gives it one). On a first-start gateway that account is the chief, no restart is
needed, and the host's [own accounts](access.md#the-hosts-own-accounts) check the password.

The other way is to start the gateway once with `AI6_EXPORTS_SHARED_STATION_TOKEN=on`, run
`ai6ctl login --first-start`, then remove the setting and restart it.

<a id="step-5"></a>
## 5. Restart the gateway and the Stations

The trust files, the gateway's key and its environment are read at start. Restart the gateway, then
each Station. Until step 6 a Station that now pins a root says on standard error that it cannot
prove itself and sends the shared token; a gateway that refuses the token takes nothing from it
until then, and the Station goes on with its Runs meanwhile
([When Universal Exports goes away](identity.md#when-universal-exports-goes-away)).

<a id="step-6"></a>
## 6. Certify each Station

On the Station's host:

```sh
ai6 secret-trust station-keys --config /etc/ai6/ai6.cfg
```

It prints four lines: `station` (its ID), `sealing-key`, `signing-key` and `prompt-key`. Check the
ID, carry the lines to the certifying host and sign them there:

```sh
ai6 secret-trust certify-station --issuer root.key --station hq-1 \
  --sealing-key SEALING_KEY --signing-key SIGNING_KEY --prompt-key PROMPT_KEY \
  --headquarters --serial 1 --days 90 --out hq-1.cert
```

- `--prompt-key` lets the Station carry an Agent's request for a secret to a person.
- `--headquarters` lets M's key be sealed to the Station (step 7). Leave it out for a Station that
  is never to sign.
- M's key can sign a Station's certificate in the root's place:
  `--issuer m.key --issuer-certificate m.cert`.

Carry `hq-1.cert` back to `hq-1`, leave it as `sealing.cert` in the identity directory, and restart
the Station: it publishes the certificate to the Registry at start, which is where others find the
key to seal to. (`--publish` in place of `--out` stores it in the Registry from a host whose
`ai6.cfg` reaches it.) Do the same for `hq-2`.

A Station that now proves itself no longer says that it cannot, and the gateway accepts what it
publishes.

**Turn the shared token off**, where step 4 turned it on. When every Station has its certificate,
restart the gateway with `AI6_EXPORTS_SHARED_STATION_TOKEN=on` still set and watch its standard
error: it prints `a Station request used the shared Station token` at the first use after it starts,
so no such line after a few minutes of polling means no Station uses the token any more. Then set
`AI6_EXPORTS_SHARED_STATION_TOKEN=off`, or remove the setting (`auto` refuses the token while a root
is pinned), and restart the gateway. A Station's `[unex] station_token` is then never sent while its
certificate holds; the gateway still needs its own copy to start.

<a id="step-7"></a>
## 7. Seal M's key

Until a Station holds M's key, no secret can be stored. Carry `m.key` and `m.cert` to the host of a
Station certified with `--headquarters` and seal the key to every such Station:

```sh
ai6 secret-trust seal-key --config /etc/ai6/ai6.cfg --key m.key --certificate m.cert \
  --station hq-1 --station hq-2
```

Then delete that copy of `m.key` (the certifying host keeps it) and restart each Station named:
a Station takes M's key up at start. Any of them can sign.

The other way is a file that a vault or HSM agent writes on the Station's host, named with
`--signer-file PATH` in step 3, its certificate in `PATH.cert`; M's key then never enters the
Registry, and this step is left out.

To see the whole chain work, store a value and open it on a Station:

```sh
printf 'not-a-real-value' | ai6ctl secret put trust-check --scope global --stations hq-1
ai6 secret-trust check trust-check --config /etc/ai6/ai6.cfg
```

The second command, on `hq-1`, prints the value's scope, revision, key ID and SHA-256, never the
value. `ai6ctl secret remove trust-check --scope global` takes it away again.

<a id="step-8"></a>
## 8. Renew before a certificate ends

Every certificate holds for the `--days` it was signed for. Renew each one early enough to leave
some days of overlap. A new certificate of the same subject needs a higher `--serial`, and whoever
saw it refuses a lower one from then on.

- **The gateway's**: certify the same key again, replace `gateway.key.cert` and restart the gateway.
- **M's**: certify the same key again, run step 7 with the new certificate and restart those
  Stations. To replace M's key itself, make a new one, certify it at a higher serial, run step 7
  with it, then `ai6 secret-trust resign` on one of those Stations, which signs every scope key
  record again.
- **A Station's**: by itself or when asked, as the next part says, where M's certificate has the purpose
  `station-sealing`. Otherwise by hand, below. One whose certificate names no prompt key and that M's key cannot
  renew is on the Overview (`prompt-key`) with the command: the renewal by hand, with `--prompt-key`.
- **One that must stop before it expires**:
  [revoke it](credentials.md#secret-providers).

### Certificates that M's key renews

A Station that holds M's key renews its own certificate at a check-in when it has ended, names no
prompt key, or ends within `renew_certificate_before` of the `station` record's `[scheduler]` table
(seven days, or half of the certificate's life when that is shorter; `0` turns this off).

Any other Station says in its check-in that its certificate is due. M's charge and the Station's own
charge are told (`health`, flag `certificate-due`) and ask for a new one with
`renew_station_certificate`; a person does with `ai6ctl stations renew-certificate ID`, which needs
`station.enroll` on the Station. Nobody approves it.

The Station that holds M's key signs it at its next check-in: the same name, keys and purposes, the
Station's prompt key, a higher serial and as long a life as before, but never longer than M's own
certificate. It publishes it in the Registry, where the Station takes it by itself, also when the old
one has ended. A Station that is unknown, or whose certificate is revoked, gets none, and none is
signed for a certificate from before a revoked one.

The audit log has `station.certificate.renew` for the ask, then `station.certificate.renewed` with
the serial, or `station.certificate.not-renewed` with why.

### Renew a Station's certificate by hand

This is **renewal** with the Station's **same keys** (`sealing.key`, `sealing.sign` and
`sealing.prompt`), for expiry. Renew each Station early enough to allow seven days of overlap, one
Station at a time.

> **Compromised key:** this procedure does **not** rotate keys. A Station whose sealing or signing
> key is compromised needs new keys (revoke the serial it uses now first, with `--force`: a renewal
> keeps the keys, so an earlier serial alone does not shut it out, and `revoke` says so; then
> provision new keys; key replacement is not covered by `rotate-station` yet).

1. Upgrade Universal Exports first. It must provide the Station-proof-only
   `GET /v1/station/credential` route, which verifies the candidate and audits a Station and serial
   not already recorded (`station.certificate.verified`).
2. On the Station's host, run `ai6 secret-trust station-keys --config STATION_CONFIG`. Carry the
   Station ID and the printed **public** keys to the certifying host over a trusted channel.
3. On the certifying host, sign a replacement with those same public keys, a higher serial and an
   overlapping validity period (or a new one when the certificate has expired already). It must have
   the current certificate's purposes: give `--prompt-key` and `--headquarters` as before. This
   example renews serial 1.

   ```sh
   ai6 secret-trust certify-station --issuer root.key --station hq-1 \
     --sealing-key SEALING_KEY --signing-key SIGNING_KEY --prompt-key PROMPT_KEY \
     --headquarters --serial 2 --days 90 --out replacement.cert
   ```

   Carry `replacement.cert` back to the Station. Use a staging path, not the Station's active
   `sealing.cert`, and leave `--publish` off here.
4. Activate it on the Station.

   ```sh
   ai6 secret-trust rotate-station --config STATION_CONFIG --certificate replacement.cert
   ```

   The command checks the replacement against the Station's pinned root, its local keys and its
   current certificate (a current certificate that has expired still counts for this). It refuses a
   replacement that ends before the current certificate unless `--force` is given. After Universal
   Exports has verified it, the command writes a `station.certificate.activate.intent` audit record
   (stopping if it cannot), updates the Registry by compare-and-swap on the revision it read, keeps
   the replaced certificate as the previous copy (`sealing.cert.prev` here and `cert.prev` in the
   Registry) until that serial is revoked (the Station falls back to it only when the current one is
   unusable), installs the replacement as `sealing.cert` and records
   `station.certificate.activated`. A running Station takes up the new serial within 30 seconds, and
   the shared Station token can stay off throughout. A refusal from the gateway leaves the current
   certificate active. If the Registry is written and the local file is not, run the command again
   with the same file.
5. Check that the command reported the new serial, and look at the Station and its traffic in
   Universal Exports. With several gateways, check that each pins the issuer and accepts the new
   certificate. Keep both serials valid through the overlap, until every Station and gateway has the
   new one and requests under the old one have finished. **Only then** revoke the previous serial,
   from the certifying host, which must reach the Registry for this one command
   (`REGISTRY_CONFIG` is an `ai6.cfg` there whose `[registry]` names it):

   ```sh
   ai6 secret-trust revoke --config REGISTRY_CONFIG --root root.key \
     --subject station:hq-1 --serial 1 --publish
   ```

   Open the Registry to that host for the time of the command, and never carry `root.key` to a
   Station instead. A revocation counts once it is in the Registry: `--out FILE` writes a copy to
   look at or keep, and no command stores that file later.

   `revoke --publish` writes `station.certificate.revoke.intent` to the audit log before it
   publishes and `station.certificate.revoked` after, and removes a kept `cert.prev` copy of that
   serial. It refuses to revoke the serial the Station uses now unless `--force` is given. A gateway
   reads the revocation within its refresh interval (5 seconds by default). The Station signs its
   [Bohío node](bohio-node.md) record again once the old serial no longer holds, so its node's link
   to the gateway drops until it has, for some seconds. Peer TLS between
   Stations uses `identity.pem`, which is pinned
   [on its own](identity.md#rotating-a-stations-certificate).
