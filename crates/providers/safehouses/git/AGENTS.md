# `ai6-safehouse-git` — API header

Header-file-style reference for the `ai6-safehouse-git` crate: the `git` safe-house
provider for AI6, so it can be used without reading its source. It ships inside the package
and is self-contained. Development documentation lives with the source at
<https://github.com/Boriken-Dev/ai6>.

No Cargo features. MSRV: Rust 1.89. Depends on `ai6` (no default features), `sha2`, `data-encoding`, `tempfile`, and `rustix`
on Unix. The crate root exports `Git` and `GitConfig`. `Git` implements
`ai6::directorates::q::safehouse::SafeHouseProvider`; the library is both an `rlib` and the
Guatiao `cdylib` a Station loads. Provider ID: `git`. No unsafe code. Needs the `git`
command on the `PATH` of the Station that loads it; every call has a deadline (`git_timeout_ms`, 120 seconds)
and runs with `GIT_TERMINAL_PROMPT=0`.

`GitConfig` (`ToValue`, `FromValue`, `Schema`, `Default`; `Git::new(GitConfig)`): every key is
optional and each default is the value the provider used before it was a key. A Station sets
them in `[providers.git]`.

| Key | Default | What |
| --- | --- | --- |
| `base` | `HEAD` | The revision each Mission starts from |
| `branch` | `{id}-{slug}` | The name each Mission's branch gets; `{id}`, `{slug}` and `{operation}` are filled in |
| `isolate` | true | Give each Mission its own copy; off, Missions work in the source itself |
| `checkpoint_remote` | none | The remote, by name or address, each Mission's work is saved to, so a later run on another Station carries on from it; empty pushes nothing |
| `checkpoint_secs` | 300 | Seconds between saves of a running Mission's work |
| `git_timeout_ms` | 120000 | Milliseconds one Git command may run before it is killed |
| `measure_every_ms` | 250 | Milliseconds between measurements of a size-bounded command's directories |
| `carry_bytes` | 268435456 | The most bytes of a repository's own files (index, list of refs, logs, configuration) that are read for one Git command, all together; a sparse file counts by its length, a small one for 4096. They are read within `git_timeout_ms`. Past either the command is not run, the error names the file and the setting, and the work stays where it is |
| `output_bytes` | 536870912 | The most bytes one Git command may print before it is stopped, with an error that names the setting; a diff is cut there. Of what it says of an error the last 64 KiB are kept |
| `copy_bytes` | 4294967296 | The most bytes of a repository's objects that are copied for one push, or for a trial's clone. Files are copied when the Station's temporary directory (`TMPDIR`, on Windows `TMP`) is on another file system than the checkout and, on Linux, they are under 1 MiB; on one file system none is. Past it nothing is pushed, the error names the setting, and the work stays where it is |
| `alternates` | none | Directories of repositories on this machine whose objects a checkout may borrow while its work is saved |
| `require_shared_root` | true | Refuse a push whose work shares no history with its target branch (`merge-base` finds nothing against the remote's `<base>` at open, and against the branch saved to at each save or checkpoint); a branch that is absent, a remote that cannot be reached and a shallow clone are not refusals. `false` pushes such work |
| `allow_rewritten_base` | false | An Operation's setting (`workspace.settings`), carried in `SafeHouseSpec::allow_rewritten_base`; the Station's own value is not read. Off, a push (a checkpoint, or a clone's save) is also refused when the target branch was rewritten since the work began (the base was on the remote branch, by its remote-tracking ref or that ref's log, and the fetched tip no longer holds it) or the work's history no longer descends from its base (`merge-base --is-ancestor`); the refusal names the base, the tip and up to five commits. A base never pushed is not a rewrite, and a branch that is absent, a remote that cannot be reached and a shallow clone are not refusals. On pushes such work, and the Station reports it |

## Behaviour of `open(SafeHouseSpec)`

- **Isolated** (`isolate = true`): `source` must be a Git work tree. The base is
  `spec.base` resolved to a commit. When it names a branch of `origin` (`origin/main`), `spec.repository` is
  asked for the branch first (20 s) and the branch fetched when it moved (`git_timeout_ms`), through a clean bare
  repository with the Station's credential and nothing `source` configures; when that fails, or `spec.repository` is
  unset, the last fetched commit is used and `info().stale_base` says so. A worktree is added at
  `<state_root>/safe-houses/<operation>/<mission>` (names reduced to safe characters plus a
  hash) on a new branch from `spec.branch`, where `{id}`, `{slug}` (lowercased title, at
  most 40 characters) and `{operation}` are filled in and characters Git rejects become `-`.
  `state_root` must lie outside `source`. Worktrees whose directory is gone are pruned first. The
  Mission path already holding a worktree registered with `source` on a branch is adopted, work
  and all; a leftover worktree of `source` that Git no longer lists is renamed beside it (`.stale-<nanoseconds>`), not deleted; any other directory there is refused.
  A branch of that name left by an earlier run is checked out again rather than refused; one
  another worktree has checked out, or one a template with no `{id}` expands alike for every
  Mission, gets `-<mission>` appended so each Mission has its own.
- **Re-attach** (`reopen = Some(report)` with `isolate = true`): the report must be `kept`,
  name an existing worktree registered with `source`, whose checked-out branch equals
  `report.branch`, and whose `report.base` is a commit that is an ancestor of `HEAD`.
- **In place** (`isolate = false`): the run works in `source`. The base is the commit
  checked out now, or `report.base` when re-attaching (verified as an ancestor of `HEAD`).
  There is no branch. `source` may be a directory within a checkout, a linked worktree or a
  submodule. Every command reads it through a git directory of the provider's own ("In place" below).
- **From a checkpoint** (`checkpoint = Some(saved)` with `isolate = true` and no `reopen`):
  `refs/heads/<saved.branch>` is fetched at the address `saved.remote` (a bare remote name is
  refused) in a clean bare repository, as a checkpoint is pushed, and the packs it brought are
  placed in `source`'s object directory; then a new worktree on a
  new branch named `saved.branch` at `saved.commit` (or the fetched tip when that commit is
  gone). The base is `saved.base` when it is an ancestor of the commit, else the commit
  itself. A local branch of that name already in `source` is refused by Git.
- **A clone** (`clone = Some(SafeHouseClone { path, create_source, git_dir })`, which
  overrides everything above): `source` is a repository URL (`file://`, `ssh://`, `git://`,
  `http(s)://`), `user@host:path` or a local repository, bare or not; a remote helper
  (`ext::`, `fd::`) or another scheme is refused before Git runs. With `create_source` and a
  local path or `file://` URL that does not exist, `git init --bare --shared=0600` makes it
  first, its `HEAD` naming `spec.base`, private to the Station user (on Unix the directory is
  made `0700` and Git keeps what it writes there `0600`; on Windows it inherits its parent's
  access). Then `git clone -- <source> <path>` (the directory must not
  exist; its parents are made; with `git_dir`, `--separate-git-dir=<git_dir>`, which must not
  exist either, and the working tree then holds no `.git`), without hard links to a local source,
  and `<base>` checked out, following `origin/<base>`. Git does both in a git directory of the
  Station's own ("Every command" below) and the clone gets the result; a trial's `source`, a
  checkout, is read through one too. A clone's commands run with
  `core.symlinks=false` (a committed link is checked out as a
  plain file holding its target), `core.autocrlf=false`, every filter driver blanked (`filter.<d>.clean`, `smudge`
  and `process` empty, `required=false`, for `lfs` and each driver the global or system
  configuration names, read once per process) and `GIT_LFS_SKIP_SMUDGE=1`, so no
  `.gitattributes` runs a filter; the Station user's global and system configuration still
  apply otherwise (credential helpers). Branch names (`base`, a save's `branch` and `fallback`) are
  checked by `git check-ref-format --branch` rules in the provider itself (and `@` alone is
  refused), not by a Git command. A repository with no branch at all leaves `<base>` unborn (the base is empty); one with
  branches but not `<base>` is refused and the clone removed. Remote repositories are reached
  with the Station user's Git credentials. With `depth`, the clone is shallow (`--depth=N
  --no-single-branch`). The clone
  and its `checkout` run within `timeout_secs` (else `git_timeout_ms`) and, with
  `max_bytes`, are killed once the working tree and git directory hold more (measured every
  `measure_every_ms` and when the command ends); either way what the clone made is removed.

A new worktree's base is compared with the target branch at `spec.repository`, the address the Station
keeps, fetched in a clean bare repository of the provider's own; with none, nothing is asked. No remote
`source` names is ever asked, since a Run can write its configuration. Git commands that ask no remote
run for a copy as "Every command" below says.

## Run behaviour

- `info()`: path, branch, base, `supports_history = true`, `isolated`, and `detached`: the source checkout's `HEAD` was on no branch when the safe house opened (always the case in place on a detached `HEAD`; for a worktree when `base` is `HEAD`), so there is no branch to compare the work with or push it to and the shared-history and ancestry checks do not run. `stale_base` (`base`, `committed_at` in Unix seconds, `reason`) when a base on a remote could not be asked for.
- `changes()`: commits in `<base>..HEAD`, newest first, with full ID, `Name <email>` author
  and committer, and full message.
- `finish()`: an isolated worktree with no commits and a clean status is removed together
  with its branch (`kept = false`); otherwise it is kept and the report lists
  `"<short id> <subject>"` per commit. An in-place run is never removed
  (`kept = true`). A path that has disappeared reports `kept = false`.
- `checkpoint(CheckpointSpec)`: builds a tree of the worktree including uncommitted and
  untracked (not ignored) files in a private index, commits it on top of `HEAD` with
  `spec.message` (author and committer `spec.author_*` when both are set, else Git's
  configured identity), and pushes it with `--force` to `refs/heads/<branch>` of `spec.remote` from a clean
  bare repository with one remote, `origin`, at that address and the copy's objects as `alternates`: nothing
  in the copy's configuration or hooks is read by the push or its publish checks (whether the base was ever
  published is read from the copy's own remote-tracking refs of `origin`), Git may speak `https`, `ssh` and the
  address's own protocol, a bare remote name is
  refused (`spec.remote` is an address the Station keeps), the branch must be a valid ref name and not the
  branch the work is based on, and Git LFS objects and submodule commits are not pushed. With
  nothing uncommitted the commit is `HEAD` itself. The worktree, its index and `HEAD` are
  untouched. Answers the remote, branch, commit and base. An in-place run has no branch
  and is refused.
- `checkpoint(CheckpointSpec { branch: Some(b), fallback, .. })`, for a clone (any other safe house is refused): commits
  everything in the working directory itself but paths with a name starting with `.` (`git add
  --all -- . :(exclude,glob)**/.* :(exclude,glob)**/.*/**`, `git commit --no-verify` with
  `commit.gpgsign=false`, author and committer `spec.author_*`), so `HEAD` moves, then
  `git push <remote> HEAD:refs/heads/<b>` without force. A refused push fetches `<b>`,
  rebases onto it and pushes once more; when that fails too (a conflict aborts the rebase),
  `HEAD` is force-pushed to `fallback` and the answer's `branch` says so, or, without a
  fallback, the first refusal is the error. Nothing to commit and `HEAD` already on
  `<remote>/<b>` pushes nothing; an unborn `HEAD` with nothing written answers an empty
  `commit`. Each `exclude` path (a `repository_path`) is left out too, with everything
  under it (`:(exclude,literal)<path>`). With `max_bytes`, a save whose staged files hold more
  in the working tree is refused and unstaged: nothing is committed or pushed. With `record` (a `repository_path` directory), the same commit gets one entry in
  it for each file the index adds or changes against `HEAD` (`diff-index --cached
  --name-only --no-renames --diff-filter=d -z HEAD`; every staged file when `HEAD` is unborn;
  none for the directory's own files): a blob holding the path and a newline, named by its
  own object ID, which Git then checks out into the working tree. With `files`, the index is
  set to `HEAD` and each file is written as a blob of
  its own (`hash-object --no-filters --stdin`, `update-index --cacheinfo`; `None` removes it),
  so exactly those texts are committed whatever the working tree holds and nothing is read
  from it. A file with a `base` is first checked against `<b>` of the remote, fetched then
  (a branch that does not exist holds nothing): when its text's hex SHA-256 is not `base`
  (or it exists and `base` is empty) the save is refused and nothing committed; a path that is not a `repository_path` is refused. Only before a replay does Git
  write those files into the working tree (`checkout HEAD --`, `clean -f -x --`, each path
  `:(literal)`), since a rebase needs it to match `HEAD`.
- **Every command** on a copy, on the checkout copies are made from and on a clone runs in a git
  directory of the provider's own, made for that command as "In place" below says and removed after it.
  Nothing the configuration, hooks, attributes or submodules there name is started, whenever it was
  written. Beside the settings listed there, `core.` `hideDotFiles`, `logAllRefUpdates`, `protectHFS`,
  `protectNTFS` and `sharedRepository`, `lfs.storage` and `worktree.useRelativePaths` are taken. Hooks and
  automatic `gc` are off, and so is signing.
  - What a command makes is carried back as data: objects are written to the repository's object
    directory, and a ref, its log, the index, the configuration (a copy's branch section) or the list
    of reftables is replaced under the `.lock` file Git itself takes. A lock another command holds is
    waited for one second and then named in the error; a branch that moved meanwhile is left where it
    is, with an error; a command that is stopped leaves no lock. Of these only the object directory,
    which Git itself writes, may be or hold a link. The others are written through none: a directory
    there that is a link, or a lock another put in place of the provider's, is an error that names it,
    and a `config` that is a link is left as it is.
  - A copy's git directory is found from the Operation's checkout by the `gitdir` file there that
    names the copy, never from the copy's `.git`. A copy whose `.git` is not
    a file holding `gitdir: <that directory>` is still read the same way, and is never removed by
    `finish`, refuses a checkpoint, and is named in `finish`'s changes and `exports`' unexported
    lines with what a person does (put the one `gitdir:` line back, or move the files to a new
    Mission).
  - A new copy is a linked worktree as `git worktree add` leaves it, and the Run's own Git in it goes
    by the checkout's configuration.
  - An object a partial clone lacks, and a Git LFS file a new copy needs that the checkout does not
    have, is fetched from `SafeHouseSpec::repository` with the Station user's credentials, never from a
    remote or by a transfer program the checkout's configuration names; without that address it is an
    error that names what is missing. Nor is a server asked that the project's `.lfsconfig` names, which
    a Run can write: a project whose Git LFS server is elsewhere gets that error, naming the file, until
    the checkout has it (`git lfs fetch` there) or the Station user's own `lfs.url` names the server. A
    checkpoint asks no Git LFS server.
  - A clone's `origin` is asked at the address it was cloned from, or the one of its `spec.source`.
  - The identity of a commit without `spec.author_*` is what the repository's configuration and the
    files it includes say, conditional includes too. They are read as data: Git is given only who
    commits, and the Station user's own configuration as ever.
  - A link anywhere among the files Git LFS keeps in the repository (`lfs/objects`) is an error that
    names it: a checkpoint is refused, and a new copy is not made. One the Station user's own
    `lfs.storage` names is not looked at.
  - The Station's own `GIT_DIR`, `GIT_WORK_TREE`,
    `GIT_INDEX_FILE`, `GIT_OBJECT_DIRECTORY` and the like are dropped from every command.
- **In place** (`isolate = false`): no Git command opens the checkout's `.git`. For each command the
  provider makes a git directory of its own in the system's temporary directory, private and removed
  after it, and names it, the checkout's object directory (`GIT_OBJECT_DIRECTORY`) and the working
  tree outright.
  - Carried over as data, afresh each time: `HEAD` with the branch it names, `packed-refs` (or the
    reftable), the index with its time and a split index's rest, `shallow`, `info/exclude`,
    `info/attributes`, `info/sparse-checkout`. The checkout's index, refs and stash are never
    written. A link, a pipe or a device in the place of any of
    them, or of a directory above it in the git directory, is refused by name, and so is a line of
    `packed-refs` or `shallow` that Git does not write, by its number alone. A file the configuration
    includes may be a link.
  - Of the checkout's configuration (`config`, `config.worktree`, what they include without a
    condition) only these are taken: `core.` `abbrev`, `attributesFile`, `autocrlf`, `bigFileThreshold`,
    `checkStat`, `eol`, `excludesFile`, `fileMode`, `ignoreCase`, `longPaths`, `precomposeUnicode`,
    `quotePath`, `safecrlf`, `sparseCheckout`, `sparseCheckoutCone`, `symlinks`, `trustctime`; `diff.`
    `algorithm`, `context`, `indentHeuristic`, `interHunkContext`, `mnemonicPrefix`, `noprefix`,
    `renames`; `i18n.logOutputEncoding`; the object and ref format; and Git LFS's filter as
    `git lfs install --local` writes it. So no hook, filter, `core.fsmonitor`, `core.sshCommand`,
    `core.pager`, `diff.external`, diff driver, `gpg.program`, credential helper, remote,
    `insteadOf` or Git LFS extension it names is used. The Station user's global and system
    configuration apply. A repository format or extension unknown here is refused by name.
  - Alternates of the object directory are read, as objects. An object that is missing is an error:
    a partial clone's remote is not asked. Grafts and replacement refs are not followed.
  - A save (a checkpoint, or a clone's) pushes only objects of the repository itself, of its working
    tree and of a repository it may borrow from (`objects/info/alternates`, followed through those of
    the lender, and links in an object directory): one whose own configuration lists the address the
    work goes to as a remote, or that is what is at that address (`git clone --reference` or
    `--shared` of the same project), and one in a directory `alternates` names. Else it is refused,
    naming the file and what it names, before anything is staged; the work stays. The push, a replay, a
    trial's clone and the list of unpushed commits read the objects from a directory of the provider's
    own, where each file is taken as it is looked at (a second name for the file, or on another file
    system the open file or a copy, within `copy_bytes`), so what the object directory leads to
    after that changes nothing. A file with two names (a hard link) counts as the checkout's own: nothing tells them apart. A trial's checkout is held to the same rule; a new copy is not. Addresses are compared by host and path, whatever the scheme, user, port and `.git`.
  - A submodule's git directory lies in the checkout's repository or its working tree. One elsewhere is
    not read: the submodule counts as changed, and a save is refused, naming it (`git submodule
    absorbgitdirs` brings it in).
  - No Git runs inside a submodule by the submodule's configuration. A submodule's checked-out commit
    is compared as usual (`--ignore-submodules=dirty`); whether its own files changed is read through a
    git directory made for it in the same way, and submodules within it.
  - `core.worktree` is not read: the working tree is the directory that holds `.git`.
  - The checkout's git directory is found once, when the safe house is opened. One that says it is
    another checkout's (a linked worktree's or a submodule's that names another working tree, one that
    lies in another checkout, a `commondir` that leads to another repository) is refused, naming it. One
    kept elsewhere for this checkout (`git init --separate-git-dir`) is read. The checkout a copy or a
    trial's clone is made from is held to the same.
- **Filters**: a driver (`filter.<name>.clean`, `smudge`, `process`) that the checkout's own
  configuration defines or changes (scope `local` or `worktree` of `git config --show-scope`, what
  it includes with it) is blanked, and not required, when a copy is made (`git worktree add`),
  whenever it or the checkout in place is read, and in a checkpoint, since a Run can write that
  configuration. So the files of such a driver are in the copy as they are committed (a
  `git-crypt` file stays encrypted); in place, a file it decoded stays as it is in the checkout, and
  once it is changed the diff shows what the file holds, not what its driver would store. A Git LFS
  file's change shows as its pointer in both. A driver the Station user's global or system configuration
  defines runs, and so does Git LFS as `git lfs install --local` writes it, keeping its files where the
  checkout does, which must be in its git directory unless the Station user's own `lfs.storage` names
  the same place.
- `diff(bytes)`: `git diff <base>` with what is uncommitted, then the new files nothing tracks by
  name, then the submodules whose own files changed; cut to `bytes`.
- `exports()`: for a clone, `git fetch --prune --no-tags <remote>` for every configured remote (a
  remote that cannot be reached fails the call). For a worktree it fetches the Station's address
  (`SafeHouseSpec::repository`) into a clean bare repository that borrows the copy's objects,
  never a remote the copy lists; with no address nothing is asked and every commit since the
  base is unexported. `unexported` lists `"<short id>
  <subject>"` for each commit in `<base>..HEAD` that none of the remote's branches holds
  (`--not --remotes=origin/*`), so a stale or locally written remote-tracking ref never
  makes work read as exported; a commit reachable only from a tag counts as unexported. A copy
  that reads objects of a repository it may not borrow from (`alternates`) has one line in their
  place, `commits: not known, for …`, and no commit is listed.
  `.gitmodules` adds a line saying submodules are not checked, and `filter=lfs` in
  `.gitattributes` a line saying LFS objects are not checked: either makes the work read as
  unexported. `dirty` is a non-empty `git status --porcelain --untracked-files=all
  --ignore-submodules=dirty`, whatever `status.showUntrackedFiles` says, or a submodule with
  changed or new files. `ignored` lists the
  paths `git status --ignored` reports, a directory ignored whole as one entry (`target`), for
  the caller to judge. Each call reaches the network once (a clone: once per remote). A path that has
  disappeared exports nothing.
- `discard()`: removes the copy, its git directory and the Mission's
  branch, whatever they hold, locked or not; what is already gone is skipped, and a branch another
  worktree is on is refused. A clone's directory is
  removed, read-only object files included, and so is its separate git directory. An in-place
  run is refused.
- `finish()` on a clone: removed when clean and every commit is on an `origin` branch, else
  kept and its unpushed commits listed.

## Gotchas

- A malformed spec is `GUATIAO_ERR_BAD_VALUE`; a Git failure is `GUATIAO_ERR_INTERNAL`
  carrying Git's own message.
- A Mission's `source` is a local checkout; only a `clone` spec takes a URL.
- After renaming or removing a provider library, clean the plugin directory: a Station
  loads every provider library it finds.
