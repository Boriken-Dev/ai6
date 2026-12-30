# coqui-access-system

[![Version](https://img.shields.io/badge/version-0.1.0--dev-blue.svg)](https://github.com/Boriken-Dev/coqui-access/blob/main/CHANGELOG.md#unreleased)
[![Rust version](https://img.shields.io/badge/rust-1.89%2B-blue.svg)](https://github.com/Boriken-Dev/coqui-access/blob/main/Cargo.toml)
[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](https://github.com/Boriken-Dev/coqui-access/blob/main/LICENSE)
[![Docs](https://img.shields.io/badge/docs-latest-blue.svg)](https://boriken-dev.github.io/coqui-access/rust/coqui_access_system/)
[![CI](https://img.shields.io/github/actions/workflow/status/Boriken-Dev/coqui-access/test.yml)](https://github.com/Boriken-Dev/coqui-access/actions/workflows/test.yml)

**Signs people in with the operating system's own accounts** and resolves them as a
directory: PAM and NSS on Linux, FreeBSD and macOS (so SSSD or LDAP accounts the machine
knows appear too), `LogonUserW` and the NetUser API on Windows. It is read only: accounts are
managed with the OS's own tools.

## Features

- **Authenticator** — a name and a password, checked by PAM (`pam_authenticate`, then
  `pam_acct_mgmt`, so an expired or locked account is refused) or by a Windows network logon.
- **Directory** — `Person { id, name, display_name, groups }`: the uid, or the SID on
  Windows; the GECOS or full name; the account's groups (local groups on Windows).
- **Accounts that may sign in now** — on Unix a lookup asks PAM (`pam_acct_mgmt`, no password), so
  an expired account is not found; on Windows a disabled one is not.
- **Narrowing** — a lowest uid (by default the platform's first person uid, so root and
  service accounts stay out) and a list of groups an account must be in.

## Installation

```bash
cargo add coqui-access-system --git https://github.com/Boriken-Dev/coqui-access
```

Build `coqui-access-system-plugin` for the loadable library. No Cargo features.

## Quick start

Provider id `coqui_access_system`; every key is optional:

```toml
pam_service = "coqui-access"   # /etc/pam.d/coqui-access on Unix
account_check = "pam"          # Unix: a lookup asks PAM; "off" finds expired accounts too
min_uid = 1000                 # the platform's first person uid by default; 0 admits root
groups = ["staff"]             # empty admits any account
domain = "."                   # Windows: the machine's own accounts
```

In code:

```rust,no_run
use coqui_access::{Attempt, Authenticator, Verdict};
use coqui_access_system::SystemAccounts;

let accounts = SystemAccounts::builder().groups(["staff"]).build()?;
let verdict = accounts.authenticate(Attempt {
    name: Some("alice".into()),
    secret: Some("correct horse".into()),
    ..Attempt::default()
})?;
assert!(matches!(verdict, Verdict::Valid(_) | Verdict::Invalid | Verdict::Unknown));
# Ok::<(), coqui_access::guatiao::library::ProviderError>(())
```

## API overview

| Item | Purpose |
| --- | --- |
| `SystemAccounts` | The provider: `builder()`, `new(config)`, `config()`, `Authenticator` and `Directory`. |
| `SystemAccountsConfig` | The Guatiao configuration; `non_defaults()` reports what it admits beyond the defaults. |
| `AccountCheck` | `Pam` (the default) or `Off`: whether a lookup asks PAM. |
| `NonDefault` | `AdmitsRoot`, `AdmitsServiceAccounts`, `AdmitsDisabledAccounts`. |
| `SUPPORTED`, `DEFAULT_*` | Whether this build reaches an account database, and the defaults. |

## PAM service

The provider checks passwords and accounts under the PAM service `pam_service` (default
`coqui-access`). Give it a file in `/etc/pam.d` that does what the machine's login does, for
example on Fedora:

```text
auth     include  system-auth
account  include  system-auth
```

on Debian and Ubuntu `@include common-auth` / `@include common-account`, and on FreeBSD
`auth include system` / `account include system`. On macOS the stock `chkpasswd` service does the
job: set `pam_service = "chkpasswd"`. Under `pam_unix` (Linux, FreeBSD) checking another account's password needs root; macOS's `pam_opendirectory` does not.

The `auth` line is for passwords and the `account` line for both: a sign-in asks it after the
password, and a lookup asks it alone. Without a file, or without one of the lines, PAM uses
`other`, which refuses everyone on Fedora and macOS. With `account_check = "pam"`:

- building the provider fails when the service has no file, or a file with no line PAM reads as an
  account rule, and says which;
- a lookup answers nobody for an account PAM refuses: expired, not admitted at this hour, or with
  a password that must be changed first. On Linux a locked password (`passwd -l`) or a `nologin`
  shell is not a refusal; `chage -E 0` is. On FreeBSD `pw lock` is a refusal when root asks, and a
  process that is not root does not see it;
- an account the service's rules do not admit (outside an allowed group, for instance) is found by
  no lookup, whatever way the person signed in: a password, a key, a certificate, a ticket;
- a lookup is an error, never the person, when PAM could not say. On Linux `pam_unix` tells a
  process that is not root about its own account only, so a service that looks up others runs as
  root or sets `account_check = "off"`;
- each lookup runs the service's account modules, which may start a process, ask a server or write
  a log or audit record;
- before Linux-PAM 1.7.2 an `account` line with `pam_faillock` clears the failure count at every
  lookup: `AGENTS.md` has a service file that does not.

`account_check = "off"` asks nothing and finds every account NSS knows. `AGENTS.md` has the tables
of what was measured.

### Accounts from a directory, through SSSD

Whether a disabled account of the directory is refused depends on the domain's `access_provider`
in `sssd.conf`:

| `access_provider` | A disabled account |
| --- | --- |
| `permit` (the default), `simple` | is found: neither looks at it |
| `ad` | is refused |
| `ldap` | is refused with `ldap_access_order = expire` and `ldap_account_expire_policy = ad` |

With `ad`, access by group policy is on by default and refuses a PAM service it does not know, so
nobody of the domain is found until the service is named: `ad_gpo_map_permit = +coqui-access`. See
`sssd-ad(5)`, `sssd-ldap(5)` and `sssd-simple(5)`.

## Development

```bash
cargo test -p coqui-access-system
cargo clippy -p coqui-access-system --all-targets -- -D warnings
```

Building on Unix links the system's `libpam` (Debian and Ubuntu: `libpam0g-dev`; Fedora:
`pam-devel`). The real sign-in tests are ignored by default; `tests/real_login.rs` says how to
run them against a throwaway account. `tests/account_check.rs` makes its own accounts in
containers of Fedora and Debian (`COQUI_TEST_PAM=podman`, or `docker`).

### Releasing

This project follows [Semantic Versioning](https://semver.org/) and keeps a
[`CHANGELOG.md`](https://github.com/Boriken-Dev/coqui-access/blob/main/CHANGELOG.md).
Pushing a tag matching `v*` triggers the release workflow of the repository.

## License

MPL-2.0 — see [LICENSE](https://github.com/Boriken-Dev/coqui-access/blob/main/LICENSE).
