#!/usr/bin/env bash
# Tells the version of a commit on main, and whether it is to be released. It prints version=...,
# release=true|false and pack=true|false, and adds them to $GITHUB_OUTPUT where that is set. It
# needs the whole history, and the tags.
#
#   tools/release-version.sh [commit]
#
# The version is the series in release.toml and the number of commits since that was set. So a commit
# has the same version wherever and whenever it is built, a later one has a higher one, and two that
# are pushed close together never want the same. The numbers between two releases are left out.
#
# A commit that has a release, is older than the newest one, or changes nothing that ships since
# then isn't released: documents, tests, checks and the files that make releases don't ship. It isn't
# worth packing where only documents have changed since.
set -euo pipefail
cd "$(dirname "$0")/.."

if [ "$(git rev-parse --is-shallow-repository)" = true ]; then
  echo "release-version: this takes the whole history, and here is only a part of it." >&2
  exit 1
fi
commit=$(git rev-parse "${1:-HEAD}^{commit}")

series=$(git show "$commit:release.toml" | sed -n 's/^series *= *"\(.*\)" *$/\1/p')
if ! [[ $series =~ ^[0-9]+\.[0-9]+$ ]]; then
  echo "release-version: release.toml's series must be like \"0.2\", not \"$series\"" >&2
  exit 1
fi
set_in=$(git log -1 --format=%H -G'^series *=' "$commit" -- release.toml)
version=$series.$(git rev-list --count "$set_in..$commit")

# The paths that don't change what ships, and those that are only read.
not_shipped='(\.md$|^docs/|^\.github/|/tests/|^release\.toml$|^tools/(release-version|set-version|ci|try-release)\.sh$|^tools/(tap|opens)\.py$|^rustfmt\.toml$|^\.gitignore$)'
only_read='(\.md$|^docs/)'

tell() {
  echo "release-version: $1"
  shift
  printf '%s\n' "version=$version" "release=$1" "pack=$2"
  if [ -n "${GITHUB_OUTPUT:-}" ]; then
    printf '%s\n' "version=$version" "release=$1" "pack=$2" >> "$GITHUB_OUTPUT"
  fi
  exit 0
}

newest=$(git tag -l 'v*' | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' | sort -V | tail -n 1 || true)
[ -n "$newest" ] || tell "nothing is released yet." true true
if git tag --points-at "$commit" | grep -qE '^v[0-9]+\.[0-9]+\.[0-9]+$'; then
  tell "$commit is released already." false true
fi
if ! git merge-base --is-ancestor "$newest" "$commit"; then
  tell "$commit doesn't have all that is in $newest, so it isn't released." false true
fi
# A series behind one already released is a mistake: 0.1.x after 0.2.0 would read as older.
if [ "$(printf '%s\n' "v$version" "$newest" | sort -V | tail -n 1)" != "v$version" ]; then
  echo "release-version: this would be $version, but $newest is already out. Raise the series in release.toml." >&2
  exit 1
fi
changed=$(git diff --name-only "$newest" "$commit")
shipped=$(grep -Ev "$not_shipped" <<< "$changed" || true)
if [ -n "$shipped" ]; then
  echo "changed since $newest:"
  # shellcheck disable=SC2001
  sed 's/^/  /' <<< "$shipped"
  tell "$commit is to be $version." true true
fi
if grep -qEv "$only_read" <<< "$changed"; then
  tell "nothing that ships changed since $newest." false true
fi
tell "only documents changed since $newest." false false
