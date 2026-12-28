#!/bin/sh
# Usage: sh pub-git/prepare.sh PUB_CACHE
# Gives a copy of pub/ what an offline `pub get` reads beside the git checkouts, which a branch
# cannot carry: each checkout's .git/pub-packages, and under git/cache a clone of each repository
# of pub-git/list. pub-git/prepare.ps1 is the same for PowerShell.
set -eu
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
cache=$(CDPATH='' cd -- "$1" && pwd)

for checkout in "$cache"/git/*/; do
  case $checkout in */git/cache/ | */git/\*/) continue ;; esac
  # Pub fills it in itself.
  mkdir -p "$checkout.git"
  [ -f "$checkout.git/pub-packages" ] || : >"$checkout.git/pub-packages"
done

sha1() {
  if command -v sha1sum >/dev/null 2>&1; then sha1sum; else shasum; fi | cut -d' ' -f1
}

# Pub asks the clone only whether it has the locked commit, and reads pubspec.yaml files at it. A
# commit made here holds those files and stands for the locked one through refs/replace. The remote
# lets a later `pub get` with a network fetch into the clone as into its own.
while read -r url rev; do
  case $url in '' | '#'*) continue ;; esac
  name=${url##*/}
  name=$(printf %s "${name%.git}" | tr -c 'a-zA-Z0-9._-' _ | cut -c1-50)
  mirror=$cache/git/cache/$name-$(printf %s "$url" | sha1)
  [ ! -e "$mirror" ] || continue
  checkout=$cache/git/$name-$rev
  [ -d "$checkout" ] || {
    echo "prepare.sh: no checkout $checkout for $url" >&2
    exit 1
  }
  rm -rf "$mirror.partial"
  mkdir -p "$cache/git/cache"
  git init -q --bare "$mirror.partial"
  git -C "$checkout" --git-dir="$mirror.partial" --work-tree=. -c core.autocrlf=false \
    add -f -- '*pubspec.yaml'
  tree=$(git --git-dir="$mirror.partial" write-tree)
  commit=$(git --git-dir="$mirror.partial" -c user.name=ai6 -c user.email=ai6@invalid \
    commit-tree -m "stands for $rev" "$tree")
  git --git-dir="$mirror.partial" update-ref "refs/replace/$rev" "$commit"
  rm -f "$mirror.partial/index"
  git --git-dir="$mirror.partial" config remote.origin.url "$url"
  git --git-dir="$mirror.partial" config remote.origin.fetch '+refs/*:refs/*'
  git --git-dir="$mirror.partial" config remote.origin.mirror true
  mv "$mirror.partial" "$mirror"
done <"$here/list"
