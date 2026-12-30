# `coqui-access-system` — API header

Header-file-style reference for the `coqui-access-system` crate: every public item with its
signature, contract and gotchas, so the crate can be used without reading its source. It
ships inside the package and is self-contained. Development documentation lives with the
source at <https://github.com/Boriken-Dev/coqui-access>.

MSRV Rust 1.89. No Cargo features. Depends on `coqui-access`, `coqui-builder` and `guatiao-builder`; on Unix on `uzers` (NSS),
`nonstick` (PAM, linking the system `libpam`) and `libc`, on Windows on `windows-sys`. Everything is at
the root. `unsafe` lives in `src/os/windows.rs` (the Win32 calls) and `src/os/sigchld.rs`
(`sigaction`), checked by `tests/unsafe_stays_in_os.rs`; the root is `#![deny(unsafe_code)]`. The loadable library
is the separate crate `coqui-access-system-plugin`.

```rust
pub const DEFAULT_PAM_SERVICE: &str = "coqui-access";
pub const DEFAULT_MIN_UID: u32;          // Linux 1000, FreeBSD 1001, macOS 501, other Unix 1000, Windows 0
pub const DEFAULT_DOMAIN: &str = ".";
pub const SUPPORTED: bool;               // Unix and Windows

#[non_exhaustive]                        // coqui_builder::Describe; deny_unknown_fields
pub struct SystemAccountsConfig {
    pub pam_service: String,             // default DEFAULT_PAM_SERVICE (Unix)
    pub account_check: AccountCheck,     // default Pam (Unix; no effect on Windows)
    pub min_uid: u32,                    // default DEFAULT_MIN_UID (Unix); 0 admits root
    pub groups: Vec<String>,             // default empty = any account
    pub domain: String,                  // default "." (Windows): the machine's own accounts
}
impl Default for SystemAccountsConfig;   // the defaults above
impl SystemAccountsConfig { pub fn non_defaults(&self) -> Vec<NonDefault>; }

#[non_exhaustive]                        // Leaf, kebab-case: "pam", "off"; Copy, Eq, Default = Pam
pub enum AccountCheck { Pam, Off }

#[non_exhaustive]
pub enum NonDefault { AdmitsRoot, AdmitsServiceAccounts, AdmitsDisabledAccounts }   // Display; Copy, Eq

pub struct SystemAccountsBuilder;        // Debug, Clone, Default, must_use
impl SystemAccountsBuilder {
    pub fn pam_service(self, service: impl Into<String>) -> Self;
    pub fn account_check(self, check: AccountCheck) -> Self;
    pub fn min_uid(self, uid: u32) -> Self;
    pub fn groups(self, groups: impl IntoIterator<Item = impl Into<String>>) -> Self;
    pub fn domain(self, domain: impl Into<String>) -> Self;
    pub fn build(self) -> Result<SystemAccounts, ProviderError>;
}

pub struct SystemAccounts;               // provider id "coqui_access_system", config Described<SystemAccountsConfig>
impl SystemAccounts {
    pub fn builder() -> SystemAccountsBuilder;
    pub fn new(config: SystemAccountsConfig) -> Result<Self, ProviderError>;
    pub fn config(&self) -> &SystemAccountsConfig;
}
impl TryFrom<SystemAccountsConfig> for SystemAccounts;      // Error = ProviderError
impl TryFrom<guatiao_builder::Described<SystemAccountsConfig>> for SystemAccounts;   // the provider config
impl Authenticator for SystemAccounts;   // takes "password"
impl Directory for SystemAccounts;       // by "id" or "name"
```

## Behaviour

- `build` performs no lookup. It is `GUATIAO_ERR_UNSUPPORTED` where `SUPPORTED` is false, and
  `GUATIAO_ERR_BAD_VALUE` for an empty `pam_service` or one holding `/`, an empty `domain`, an
  empty group, or a control character in any of them. On Unix with `account_check` `pam` it is
  also `GUATIAO_ERR_BAD_VALUE` when PAM would find no file for `pam_service` that this process can
  read, or no account rule in it; the message names the file, what it lacks and the setting. An
  account rule is `account` or `-account`, a control PAM knows and a module, or a line that takes
  in another file (`@include`, `account include`, `account substack`); the other file is not read.
  Where the file is looked for, Linux-PAM: `/etc/pam.d/<service>`,
  `/usr/lib/pam.d/<service>` (the name in lower case), and a line of `/etc/pam.conf` only where
  neither folder exists. FreeBSD and macOS: also `/etc/pam.conf` beside `pam.d`, the same two
  under `/usr/local`, and on macOS the managed folder and `/usr/share/pam.d`. A folder a
  distribution compiled into its own libpam is not known here: a file in `/etc/pam.d` always is.
- An account is **admitted** when its uid is at least `min_uid` (Unix) and, with `groups`
  set, it belongs to one of them. `non_defaults()` reports `AdmitsRoot` for `min_uid` 0 and
  `AdmitsServiceAccounts` for one below `DEFAULT_MIN_UID`, and `AdmitsDisabledAccounts` for
  `account_check` `off`, on Unix; nothing is refused for it.
  Windows accounts carry no uid, so there a `min_uid` other than `DEFAULT_MIN_UID` is `GUATIAO_ERR_BAD_VALUE`.
- `authenticate`: no name or no secret, a name the OS does not have, or one not admitted, is
  `Unknown`; an empty password, a disabled account, a wrong password, or an account the OS
  refuses now (expired, locked, password to change, outside its hours) is `Invalid`; success
  is `Valid(Lookup { by: "id", value, owner })` with the uid as decimal text, or the SID string
  (`S-1-5-21-…`) on Windows. Anything else the OS reports is `GUATIAO_ERR_INTERNAL` ("could
  not find out").
- Unix: accounts and groups come from NSS (`getpwnam`, `getpwuid`, `getgrouplist`), so SSSD
  and LDAP accounts the machine knows appear. The password is checked with
  `pam_authenticate` then `pam_acct_mgmt` under `pam_service`, the user name set; the
  conversation answers the masked prompt with the password and refuses any other prompt
  (an OTP module asking an echoed question makes the attempt `Invalid`).
- Windows: `LogonUserW(name, domain, password, LOGON32_LOGON_NETWORK)`; the token is closed
  at once. With `domain` `.`, accounts come from `NetUserGetInfo` level 23 (name, full name,
  `UF_ACCOUNTDISABLE`, SID) on this machine; with another domain, from
  `LookupAccountNameW("domain\name")`, with no display name or disabled flag. Groups are the
  account's local groups, `NetUserGetLocalGroups` with `LG_INCLUDE_INDIRECT`. A name holding
  `\` or `@` is not looked up.
- `lookup` by `id` (uid text of digits only, or a SID string naming a user) or `name`; any
  other `by`, an empty value or one holding NUL, an unadmitted or disabled account is `None`.
  On Unix "disabled" is what PAM says (below).
  `Person { id, name, display_name, groups, owner, attributes }`: the GECOS name's first field or the Windows
  full name; groups by name, the primary group first on Unix; `owner` is the SID on Windows and `<uid>:<name>`
  on Unix (since a bare uid or name may be reused). On Unix `attributes` holds `uid` (decimal text) and `home`
  (the account's home directory), which a per-user pin file is found and trusted by; on Windows it is empty.

## The account check (Unix)

With `account_check` `pam` a lookup of an admitted account runs `pam_acct_mgmt` under
`pam_service`: the user name set, `PAM_SILENT`, no `pam_authenticate` before it, and a
conversation that answers nothing. `authenticate` asks once, with the password, and never through
its own lookup of the name. `off` asks nothing: every admitted account is found.

| PAM answers | A lookup answers |
| --- | --- |
| success | the person |
| `ACCT_EXPIRED`, `NEW_AUTHTOK_REQD`, `AUTHTOK_EXPIRED`, `CRED_EXPIRED`, `PERM_DENIED`, `AUTH_ERR`, `USER_UNKNOWN`, `MAXTRIES` | `None`: not this account now |
| anything else (`AUTHINFO_UNAVAIL`, `CRED_INSUFFICIENT`, `CONV_ERR`, a module that is not there, a system error) | `GUATIAO_ERR_INTERNAL`, naming the file and `account_check`: PAM could not say |

`AUTH_ERR` is how `pam_deny`, `pam_nologin` and `pam_succeed_if` refuse, and it can also mean that
nobody could tell:

- Debian's `common-account` passes over every `pam_unix` answer but success and a
  password to change, and ends in `pam_deny`. So where the process is not root (its effective uid)
  and the account is not its own, `AUTH_ERR` is an error, not `None`: that answer cannot be told
  from "may not read the account".
- `pam_unix` answers it when it has no process or pipe left for its helper `unix_chkpwd`, and when
  something else collects that helper: a host that waits for any child (`waitpid(-1)`), as the
  first process of a container may. A lookup is then `None` for root and for the process's own
  account. Wait for the children the host started, by their process ids.
- On Debian it is also what root gets when the helper is missing; on Fedora that is an error.

When PAM refuses an account and the service's file, or its account rule, is gone by then, the
lookup is an error too: the refusal was `other`'s.

Measured on Fedora 44 (Linux-PAM 1.7.2, `account include system-auth`, which is `pam_unix`) and on
Debian 13 (1.7.0, `@include common-account`), with the same answers to a lookup:

| Who asks | About | `pam_unix` answers | A lookup answers |
| --- | --- | --- | --- |
| root | any account | the account's state | the person or `None` |
| a plain user | itself | the account's state, through its helper `unix_chkpwd`, which may read it | the person or `None` |
| a plain user | another | `AUTHINFO_UNAVAIL` (on Debian `pam_deny` makes it `AUTH_ERR`) | an error |

| Done to the account | A lookup answers |
| --- | --- |
| `usermod -L`, `passwd -l` (a locked password) | the person: the password is locked, not the account |
| `chage -E 0` (an expired account) | `None` |
| `usermod -s /sbin/nologin` | the person, unless the service's account part has `pam_shells` |
| an expired password (`chage -d 0`, or older than `-M`, with or without `-I`) | `None`; the person when the account line is `pam_unix.so no_pass_expiry` |

Two options of `pam_unix` on the account line find more: `no_pass_expiry` somebody whose password
expired, and `broken_shadow`, for a process that is not root, every account it cannot read, an
expired one too (root still gets the account's state).

FreeBSD's `pam_unix` refuses an account locked with `pw lock` when root asks; a process that is not
root does not see the lock, and finds the person.

On Linux, to keep somebody out of lookups, expire the account; locking the password only stops
passwords.

**A sign-in, then its lookup.** The account and the process being the same, the two answers agree
under `pam_unix`: measured as root and as the account's own user, for a usable account, one with
`nologin`, an expired one and each kind of expired password. These modules can differ, because
their account part looks at what their auth part left:

- `pam_unix` with `no_pass_expiry`: an expired password makes the sign-in `Invalid`, and the lookup
  finds the person (measured).
- `pam_faillock`: it refuses in its auth part, so a lookup finds somebody it has shut out. **Before
  Linux-PAM 1.7.2 its account part clears the failure count at every lookup** (measured on 1.7.0;
  1.7.2 leaves it alone), and Fedora's `system-auth` has that line when faillock is on. A service
  file that counts and clears in the auth part keeps the count on both (measured):

  ```text
  auth     required                    pam_faillock.so preauth
  auth     [success=1 default=bad]     pam_unix.so
  auth     [default=die]               pam_faillock.so authfail
  auth     sufficient                  pam_faillock.so authsucc
  auth     required                    pam_deny.so
  account  required                    pam_unix.so
  ```

- `pam_sss` and `pam_winbind`: a domain password found expired by the sign-in is refused there and
  not by a lookup (read in their source, not measured).
- `pam_krb5`: with no sign-in before it, its account part answers "ignore". As the only account
  module that is a refusal, so **a valid sign-in is followed by a lookup of nobody**: put
  `account required pam_unix.so` beside it (read in its source, not measured).

**Accounts from SSSD.** Whether a disabled account of the directory is refused depends on the
domain's `access_provider` (sssd-ad(5), sssd-ldap(5), sssd-simple(5)): `ad` looks at
it, and `ldap` does with `ldap_access_order = expire` and `ldap_account_expire_policy = ad`;
`permit`, the default, and `simple` do not. Only
`simple` was measured, by a process that is not root: somebody outside its list is `None`
(`PERM_DENIED`), and so is an account SSSD does not know (`USER_UNKNOWN`). With `ad`, `ad_gpo_access_control` is on by default and
refuses a PAM service it does not know: `ad_gpo_map_permit = +coqui-access`.

**The service's rules hold for every way of signing in.** An account they do not admit (outside an
allowed group, for instance) is found by no lookup, also after a key, a certificate or a ticket.

**The host's SIGCHLD handler.** Linux's `pam_unix` sets SIGCHLD to its default while its helper
runs. The provider notes the host's disposition before the first of the PAM calls under way and,
after the last, puts it back if the default was left in its place; it holds no lock while PAM runs.
What remains: a child of the host that ends during a call may go unnoticed, so look for ended
children after a call too; of calls that overlap, `pam_unix` may put the handler back while another
helper runs, and a handler that waits for any child can collect it (above). `noreap` on the
`pam_unix` line leaves the signal alone. Each copy of this crate in a process counts its own calls.

## Gotchas

- **Checking another account's password needs root under `pam_unix`** (Linux, FreeBSD): run
  unprivileged, it can check only the caller's own account (through `unix_chkpwd` on Linux)
  and answers `Invalid` for the rest, right password or not. macOS's `pam_opendirectory`
  needs no root.
- **Looking up another account needs root under Linux's `pam_unix`** too, with `account_check`
  `pam`: a process that is not root gets an error for every account but its own. Run as root, or set `off`.
- **The PAM service needs a file with `auth` and `account` lines**: with no
  `/etc/pam.d/<pam_service>`, or no line of one kind in it, Linux-PAM and OpenPAM use `other`,
  which refuses everyone on Fedora and macOS: every password is `Invalid`, every lookup `None`.
  `build` refuses a missing file and one with no account rule. Other mistakes in the file (a
  misspelled module or option, an included file that is not there, a broken line beside a good one)
  can end as `None` for everybody: try a lookup of an account that exists. See the README for a file. On macOS
  the stock `chkpasswd` service checks any local account's password without root.
- **Every call blocks**: PAM may sleep seconds after a wrong password (`pam_faildelay`), and a
  directory behind NSS may be remote. With `account_check` `pam` a lookup runs the service's
  account modules each time: `pam_unix` starts its helper `unix_chkpwd` (as root too), and
  `pam_sss` or `pam_ldap` may ask a server. PAM and its modules may write a log or audit record for
  each lookup, with the account's name (`pam_sss` writes one for each refusal). Call it from a blocking thread; cache what is asked
  often.
- **An unknown name is `Unknown`, sooner than a wrong password is `Invalid`**: the time
  tells whether an account exists. Most systems publish their account list anyway.
- `COQUI_TEST_PAM=podman cargo test -p coqui-access-system --test account_check -- --ignored` runs
  the account check in throwaway containers of Fedora and Debian, on Linux. `tests/expired_account.rs`
  looks up a throwaway account expired beforehand.
- Building on Unix links `libpam` (`libpam0g-dev` on Debian and Ubuntu, `pam-devel` on Fedora).
