# Provider libraries: pins and publishers

A Station runs every provider library it loads with its own privileges, so it checks them
first (bona fides). The **pin set**, the `plugin` records of its configuration provider
(the `plugins` file, in any format, in a configuration directory, global or in `stations/<id>/`), names the
libraries it accepts:

```toml
[[library]]
file = "ai6_agent_claude.dll"
pin = "sha256:..."               # the library's own digest

[[library]]
file = "ai6_agent_codex.dll"
publisher = "ed25519:..."        # or: whoever holds this key signed it
# require = "both"               # with pin and publisher together: both must hold
```


### M on every Station and Theater

M's host tools reach a Station's host, and any Theater a Station manages, with the same verbs a
Station's charge has on its own ([a Station's charge](bohio-node.md#theaters-on-another-stations-host) acts on its
host and its Theaters; M acts on everyone's). Each takes `station` (the Station whose host it is, or
that manages the Theater) and, for a Theater, `theater`:

| Tool | Does |
| --- | --- |
| `station_host_exec` (`argv`, `cwd?`, `timeout_ms?`) | runs one command to completion; `theater` runs it on that Theater |
| `station_host_read` (`path`, `offset?`, `limit?`) | reads part of a file |
| `station_host_write` (`path`, `text`, `append?`, `create_dirs?`) | writes a file; the record carries its size and SHA-256, never its text |
| `station_host_list` (`path`) | lists a directory |
| `station_host_terminal` (`action`: `open`, `send`, `read`, `close`) | drives a terminal; one is open per Station and Theater |

Each goes through `agentic-host`'s transport, the path a Mission's Run takes to a Theater, and AI6
holds no exec, file or terminal code of its own. A Station that the Registry has never heard of, and a
Theater the Station's configuration (its own `theater` records and the global ones) does not declare,
answer as unknown, and nothing is audited or run.

**How a Theater is reached.** Headquarters dials the Theater itself, the way its record names, with the
repair key it uses for a Station's host; it does not ask the managing Station to act. There is no
Station-to-Station request channel to ask over, one would be a second protocol beside the node, and
the node route already carries per-act grants (Headquarters's grant on each node, `info`, `fs.read`,
`fs.write`, `exec`, `shell` and `session` by default) and audits every act at Headquarters, where M runs. So a
Theater whose access is `station = "<host>"` is reached through that host's node, a Theater whose
access is `local` is the managing Station's own machine and so goes through that Station's node, and
any other access (ssh, a container, a guest, a [node of its own](theaters.md#a-machine-with-a-bohio-node-of-its-own),
dialed with this Station's node key) is built from the record as the managing Station builds it,
from Headquarters's machine: where the way in is only the managing Station's (a key file on its disk, a
container on its host), the transport's own error says what is missing, and the managing Station's charge
reaches it instead.

**Judged and audited.** The verbs are judged by the profile's `repair.unattended` and `repair.permitted`
(`terminal` is a repair verb too; the `default` profile takes `exec`, `read`, `write`, `list` and
`terminal` unattended). A held verb files a request (`target=<theater>` or `target=local` leads its
arguments) and M is woken `repair_decided:<request>`; asking again with the request and the same
arguments runs it once. A verb that runs is written to the audit log first as `station.host.act`,
actor `charge:m`, `station=<id>` as the resource and `theater=<id>` in the record, and does not run
when the record cannot be written.

## Signing libraries

Signing is the normal path. A digest pin changes with every build; a signature travels with
the build, so a rebuild changes no record and one entry serves every architecture and both
sides of a rolling upgrade, which a digest cannot:

```console
ai6 plugins keygen --out publisher.key              # once, on the host that builds
ai6 plugins pin --publisher publisher.key lib/*.dll # once for each file name: the plugin records
ai6 plugins sign --key publisher.key lib/*.dll      # in every build: FILE.sig beside each library
ai6 plugins check --config ai6.cfg lib/             # before a restart
```

`keygen` prints the `publisher = "ed25519:..."` line and nothing of the key, and refuses a file
that exists. `pin --publisher` takes that `ed25519:...` text or the key's file. `sign` reads the
key only from its file. `check` says what a `strict` scan would say about each library against
the `plugin` records of this host's Station, printing its path, digest and verdict; it loads
nothing and writes no copy, and exits 1 on any refusal or when it found no library to check.
A pin set's `plugin` family applies at restart, so run it after importing and before restarting.

Copy `FILE.sig` with its library wherever libraries are copied, field runners included. A new
library name still takes one record, once: naming what may load is the policy.

## Storing pins

`pin` prints entries for the `plugins` file, in the format `-o` names. With a configuration provider that takes changes
(SQL), `--import` stores them as its `plugin` records instead, which suits digest pins, renewed
with every build:

```console
ai6 plugins pin --import --config ai6.cfg lib/*.dll                     # the global records
ai6 plugins pin --import --scope station:s1 --config ai6.cfg lib/*.dll  # one Station's own
```

Each entry replaces the record of its file name, and records for other names stay as they are.
It prints a line per library, `added`, `changed` (with the old entry and the new) or
`unchanged`, and how many records it wrote; the change is checked and kept whole, as `ai6ctl
apply` does. A Station's own record of a file overrides the global one, so writing a global pin
(`--import`, or `ai6ctl apply` of `plugin` records, its dry run included) lists each Station whose
own record pins another digest. `--station-pins replace` rewrites those records where that Station
reported the new library in its check-in, and leaves the others; `keep`, the default, changes none.
A refusal and the library's verdict in the check-in name the record the pin came from: `pinned by
the station:s1 record, revision 12; the global record pins sha256:...`, the revision being that of
the configuration the Station read. A directory of family files takes no changes, so `--import` is refused
there and writes nothing: add the printed entries to its `plugins` file. A Station applies
`plugin` records at restart.

## Approving a library from Outer Office

Under `strict`, a library no record accepts does not load. A Station lists each one it found and
did not load in its check-in (`found_libraries`: file name, digest, the kinds it declares, whether
`FILE.sig` sits beside it, and the publisher key among those its records name that the signature
verifies for), read as data without running it. A library declares its kinds, not its provider IDs,
so the IDs are known only once it loads. At most `[scheduler] found_libraries` (64) are listed.

`GET /v1/user/stations/{id}/libraries` answers them (`station.read`). The list is the Station's own
claim: the gateway shows only well-formed entries (a file name and not a path, a `sha256:` digest
of 64 lowercase hex digits, no control or invisible characters) from a Station it heard from within
`[registry] gone_dark_after`. A person who holds
`plugin.manage` on `config:plugin` approves one on the Roster page, in the Provider library records:
Outer Office shows the file name, digest, kinds and publisher, and what the gateway says will
change, before anything is stored. `POST /v1/user/stations/{id}/libraries/approve` takes the file
and digest the Station reported, `"trust": "pin"` or `"publisher"` and `confirm`; without `confirm`
it stores nothing and answers `applied: false` with `changes`, `findings` (what
the record would put outside the policy in force that the stored ones do not), the
`record_revision` it read and, for a publisher trust, the `publisher`; `confirm` has to carry both
back, a record changed since is a 409, and another key is refused.

- A pin stores `{pin = digest}` as that Station's own `plugin` record for the file, keeping a
  publisher the record already named; the answer says which pin it replaces. Only what is approved
  is written: when the Station has no record of its own for the file, a global one is not copied,
  and the preview says that the new record replaces it on that Station. A publisher trust
  stores `{publisher = key}` and is offered only when the Station recognised the signer and the
  gateway finds the key named by a `plugin` record (global or the Station's own); the preview says
  which files it is already trusted for. It admits
  anything that key signs for that file name, and the answer lists that, as for any
  publisher entry. A record requiring both a pin and a publisher is approved by pin.
- The record is the Station's own, never the global one, so approving a library on one Station
  changes what no other Station loads. Promote it by writing the global record.
- Only a file and digest the Station reported can be approved. The gateway takes no library bytes:
  the file reaches the host by deployment.
- The Station reads `plugin` records at its next start. `plugin.manage` is in no built-in role but
  `chief`; the write is audited `plugin.approve` on `config:plugin` with the person, the Station,
  the file and the digest (a refusal, including one for lacking the action, is `plugin.refused`).
  Every other write to the `plugin` family through the gateway needs `plugin.manage` too.
- A rebuild signed by a key a record already names for that file needs no approval.

## What a publisher entry gives up

**A publisher entry admits more than a digest pin does, and the compromise of its key matters more.**
Against a digest pin it gives up:

- **Exact bytes.** Any file that key signed for that name loads, an older vulnerable build
  included: nothing in a signature binds a version, so a signed old build can be put back.
- **Revocation.** A stolen key signs anything until the record changes and each host restarts.
  There is no key server and no revocation list: removing the `publisher` line, or the entry,
  is how a key or a library stops being accepted.
- **Holding no secret.** The key sits on whatever signs, where a digest pin needs none.

So under the shipped `default` policy a publisher whose signature alone is enough is reported
(`a publisher's signature alone admits its libraries: anything it signed loads, older builds
included`): the Station logs the finding at start and sends it at check-in in its `settings`.
An entry with a pin and a publisher accepts either one, so it is reported
too, unless it says `require = "both"`. With `require = "both"` the library must be those exact
bytes and carry the signature: it gives none of this up and is not reported, and every rebuild
is a change to its record, as with a digest pin.

Keep the key on the host that builds, never on a Station, which needs only the public half. On
Unix `keygen` writes it `0600`; on Windows the file takes its directory's access list, so put it
in a directory only you can read. A CI system should get it only for release builds, as a
repository secret. To rotate, sign everything with the new key, copy the signatures out and
change the records together, then restart; one key per entry is the whole model, with no list
of keys to overlap them, so a host restarted between the two steps refuses what does not match.

For development `profile = "report"` is the setting: everything loads from where it was found
and needs no signature, and each library no entry accepts is listed.

## The signature's format

What `sign` writes, for anything that signs without `ai6`: Ed25519 over the tag
`ai6-provider-library-v1`, a NUL, the library's file name, a NUL and the library's 32-byte
SHA-256, shipped as the 64 bytes of `FILE.sig`. The name is part of what is signed, so a library
signed for one slot does not load in another. With OpenSSL and a POSIX shell:

```console
{ printf 'ai6-provider-library-v1\0%s\0' ai6_agent_codex.dll
  openssl dgst -sha256 -binary ai6_agent_codex.dll; } > message.bin
openssl pkeyutl -sign -rawin -inkey publisher.pem -in message.bin -out ai6_agent_codex.dll.sig
openssl pkey -in publisher.pem -pubout -outform DER | tail -c 32 | od -An -tx1 | tr -d ' \n'
```

The last line prints the key's 64 hex digits for `publisher = "ed25519:..."`. `ai6 plugins sign`
and `pin --publisher` read such a key too.

## Providers written in other languages

A provider need not be a Rust library. Guatiao loads providers written in Python, JavaScript, Lua,
Rhai and WebAssembly through a **source file**: a native library that declares `source=<type>`
(`guatiao_source_py`, `guatiao_source_js`, ...). A provider is then a **script library**: a
manifest `NAME.guatiao` (TOML) with `type` naming the source (`python`, `js`, `lua`, `rhai`,
`wasm` or `remote`), the `kinds` its providers serve and the `paths` where its code is, and the
files under those paths. A Station reads both from the same configured plugin paths as native
libraries: a directory's source files, and the manifests in it and in its immediate
subdirectories; a manifest named as a path is read too.

Every way a provider arrives passes the same checks, under the same profiles, with the same
messages and the same approval from Outer Office:

- **A source file** is code the Station maps, so it is pinned by the digest of its bytes (or
  signed) by its own file name and refused when unpinned, exactly as a provider library is.
- **A script library** is pinned, and signed, by its manifest's file name. Its digest is
  SHA-256 over one byte string: for each file in name order (the manifest, then every file under
  its `paths`, with the signature `NAME.guatiao.sig` left out), the length of its name, the name, the length of its
  content and the content, each length 8 bytes big endian. `ai6 plugins pin` and `ai6 plugins sign`
  take the manifest and print or write exactly that. Under `strict` the check of the registry that
  serves it admits the SHA-256 of each file of an accepted library and no other file a source reads
  for it: a file changed after the pin was checked is refused when the source reads it.
- **What is refused** under every profile that checks (`strict` and `report`; only `off` checks
  nothing), since such a library cannot be told from another by its bytes: a `paths` entry that
  is absolute, leaves the manifest's directory, or has a symbolic link on its way; a symbolic
  link, a `__pycache__` directory (in any case), a `.pyc` or `.pyo` file, or a name that is not UTF-8 anywhere under the paths; a
  `module` that is not a plain name (no `/`, `\`, `:` or `..`) or is not a file under `paths`
  that the pin covers (a dotted Python module only as `a/b.py`, with `a/__init__.py` in the bundle
  too; Python, Lua, Rhai and WebAssembly libraries need one); a JavaScript entry
  (`main`, or `main` in `package.json`) that is not a file of the bundle. An empty `paths` is the
  manifest's directory, as guatiao reads it. A library whose `paths` is `["."]` includes
  everything in its directory, so give each library a directory of its own.
- **Limits.** A library is walked by metadata first and refused before any file is read when it
  has more than 10,000 files and directories together (guatiao's limit counts files), 512 MiB,
  directories nested deeper than 8, more than 64 `paths` entries (each once, and none under
  another), or a manifest over 1 MiB; its files are then hashed as streams, each read to
  the length the walk saw and refused if it grew. `PluginPolicy::bundle_limits`
  raises them, and each limit raised is reported. The pin check sees the SHA-256
  only, so a library pinned by another digest never matches.
- **A manifest that names `child`** (a `remote` library's server program) is refused under every
  profile that checks, and nothing is read for it: a program the bundle's digest does not cover is
  code the pin cannot vouch for. Guatiao itself refuses `child` in a peer manifest, so only a
  source setting an operator wrote could reach it. Start a peer server yourself and name it by
  address.
- **Verified load.** Every plugin loads through Guatiao's verified load, held in place (a Windows
  file is held open and unwritable until it is unloaded, a Linux file is mapped from a sealed
  anonymous copy of the bytes that were checked), whatever the profile: nothing is copied, and no
  process mixes verified and unverified loads. A Python source refuses extension modules and zips
  while a check is set, so a Python library holds source files only.
- **Libraries beside a plugin.** A library resolves its own imports beside itself. Guatiao checks
  the imports in its import table and, on Linux, those found through `$ORIGIN`; it does not check a
  delay-loaded import or a library the plugin loads itself at run time (`LoadLibrary`, `dlopen`).
  Under `strict` a plugin directory that holds a shared library (`.so`, `.dylib`, `.dll`) no pin
  accepts is not loaded, and `failed` names the file. A source file's setting that its schema marks
  as giving something up (Python's `paths`, `home` and `isolation = "inherit"`, a lifted limit) is
  refused under `strict` and reported under another profile. What a scan
  writes for its sources (the kind descriptions, copies of a source file for another reach) goes
  under `plugins/` in the state directory, which only the Station's account may change.
- **An upgrade needs a stop.** On Windows a loaded plugin stays held open and unwritable until
  the process ends, so replacing one means stopping the Station first. On Linux the loaded bytes
  are a sealed copy, and the file on disk may be replaced while the Station runs (the running
  process keeps the old build until it restarts).
- **A manifest with no source file** of its type on the paths is reported in `failed`; a source
  file with no manifest to serve is not run.

The sources are handed the kind descriptions of every AI6 kind (`crates/ai6/kinds.json`, kept
current by a test and written by the Station for the scan), which a provider written in another
language builds its kinds from: in Python `kinds.kinds_of(document)`, in JavaScript
`kindsOf(document)`. A source file declares its own settings as a JSON Schema
(`guatiao_source_settings`), which the scan reads without running the file and reports in
`source_settings` of the scan summary with the form over it (a file that declares none is not
served, and `failed` says so). The settings (`isolation`, `paths`, `home`, `limits`, ...) come from
`PluginPolicy::source_settings`; a key the schema does not declare, or a value of the wrong kind,
keeps the source from being added. Each setting given at other than the default the schema
declares is passed to the source and listed in `notices` of the scan summary under every profile,
with its key, value and default (a secret's value is `[secret]`); a source tells what it was given
that differs from its default in `notes` of the scan summary the same way, and the remote source's
TLS differences from the modern profile reach `notes` only, when it first serves.

**Scripts run with the Station's own powers.** A Python, JavaScript, Lua, Rhai or WebAssembly
provider is no more confined than a native one: it runs in the Station's process as the Station's
account, so the pin is the whole defence and a pinned script is trusted like a pinned library.
Every script library of one type shares one interpreter, so one can see
and change what another imported (the Python source runs one CPython per process, whatever its
source files, so it shares one for every Python library; see Reach below). Python starts `isolated` unless the source settings say
otherwise (only the standard library and `paths`, no environment, no user site); under
`shipped` or `inherit` the installation's `site-packages` is read, and any `.pth` file there
runs code at start, so those are settings that an operator chooses. Python's bytecode
cannot be redirected from here (the source ignores `PYTHON*` variables); the verified copy is
read-only, so none is written beside the code, and a library holding `__pycache__` is refused.
Lua's `io`, `os`, `dofile`, `loadfile` and `require` are available to a Lua provider and cannot
be turned off from AI6. `dirs` and `manifests` in a source's settings are dropped and reported:
only the scan names the libraries a source serves.

**Reach.** A script library sees no other provider unless its pin record (`reach` in
the `plugins` file, the provider kinds it may look up or bind) says so, and never because its manifest
does. The kinds are the owner's, set before any library opens, and a source that cannot be scoped
serves no library at all. Reach covers only what a library looks up through its host: objects AI6
passes it as arguments, and calls into a provider it can see that has a wider reach, are outside it.
For JavaScript each library is served at its own reach, which holds because each library has its own
host. It does not hold for Python: every Python library of a process can use any other's host (and
`ctypes`), so all are served at the union of the Python libraries' reaches. A Station whose Python
libraries differ in reach says so at start, naming each library the union
widens and the kinds it adds; give every Python library the same reach, or none, to hold it to what
its pin approved. `ai6 plugins pin`, the gateway's approval of a library and the start report each
show a reach, and a reach is never a default: an empty one is strict.

A *remote* manifest names a peer; the pin covers the manifest (where it connects and how), not the
code that runs there. Guatiao's `watch_dir` loads whatever appears in a directory with no hook for
a check, so a Station does not use it: libraries are read at a scan.

## Profiles

The **profile** (`--plugin-profile`, else `ai6.cfg`'s `[station.plugins] profile`; each host's own,
never the shared provider's) decides what loads:

| Profile | Default when | What loads |
| --- | --- | --- |
| `strict` | a pin set exists | only libraries a pin or publisher accepts. Each is read once, checked, and mapped from those same bytes (Guatiao's verified load), never opened again by its path. A refusal names the expected and found digests or the publisher. |
| `report` | there is no pin set | every library; each one no entry accepts is reported |
| `off` | never | every library, unchecked (itself reported) |

At startup the Station logs configured choices and reports unpinned libraries allowed by the
profile as risk status, at information level. A library loaded despite a pin mismatch produces a
warning that names the mismatch. `GET /internal/plugins` lists each library's digest and verdict,
and what the policy in force finds about the libraries is in the Station's `settings` at check-in. The scan checks libraries
that declare an AI6 provider kind.

Every profile loads through the verified load, so a process never mixes verified and unverified
loads. Where a file is held (Windows: open, shared for reading only; Linux: a sealed anonymous
file) is Guatiao's, and nothing is copied or cleared. A platform that cannot hold a file loads no
provider library and says so in `failed`.

Every command that loads providers checks them the same way, with the same defaults:
`ai6 theater provision`, Universal Exports for its access providers (the provider's `plugin`
records, `[unex.plugins] profile` or `--plugin-profile`), and the field runner
(`ai6 runner serve --pins PATH --plugin-profile P`; a Station starting one on its own host writes
the pins it resolved into the runner's state directory and passes them). Each
prints what it refused and what it reports when it starts. A Station hands every runner it starts its record's `[runner]` and
`[providers.<id>]` tables (`--settings`, [The field runner](theaters.md#the-field-runner)).

What a pin covers is the library file. A library that imports another non-system library
gets it from wherever the operating system's loader finds it; on Windows that includes
the directory of the executable, the current directory and `PATH`, which no pin covers.
AI6's own providers import only system libraries.
