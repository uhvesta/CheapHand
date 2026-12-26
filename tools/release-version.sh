#!/usr/bin/env bash
# Tells whether a commit on main is released, and as which version. It prints version=... and
# release=true|false, and adds them to $GITHUB_OUTPUT where that is set. It needs the tags.
#
#   tools/release-version.sh [commit]
#
# The version is the newest vX.Y.N of the series in release.toml plus one, or X.Y.0. A commit that
# has a release, is older than the newest one, or changes nothing that ships since then has none:
# documents, tests, checks and the files that make releases don't ship. The rules are those of
# knowledge-base.
set -euo pipefail
cd "$(dirname "$0")/.."

commit=$(git rev-parse "${1:-HEAD}^{commit}")

series=$(sed -n 's/^series *= *"\(.*\)" *$/\1/p' release.toml)
if ! [[ $series =~ ^[0-9]+\.[0-9]+$ ]]; then
  echo "release-version: release.toml's series must be like \"0.2\", not \"$series\"" >&2
  exit 1
fi

# The paths that don't change what ships.
not_shipped='(\.md$|^docs/|^\.github/|/tests/|^release\.toml$|^tools/(release-version|set-version|ci)\.sh$|^tools/(tap|opens)\.py$|^tools/try-release\.sh$|^rustfmt\.toml$|^\.gitignore$)'

output() {
  echo "version=$1"
  echo "release=$2"
  if [ -n "${GITHUB_OUTPUT:-}" ]; then
    { echo "version=$1"; echo "release=$2"; } >> "$GITHUB_OUTPUT"
  fi
}

# A series that is behind one already released is a mistake, not a
# release: 0.1.x after 0.2.0 would read as the newest.
newest=$(git tag -l 'v[0-9]*.[0-9]*.[0-9]*' | sed 's/^v//' | grep -E '^[0-9]+\.[0-9]+\.[0-9]+$' | sort -V | tail -1 || true)
if [ -n "$newest" ]; then
  newest_series=${newest%.*}
  if [ "$(printf '%s\n%s\n' "$series" "$newest_series" | sort -V | tail -1)" != "$series" ]; then
    echo "release-version: release.toml says $series, but $newest is already out" >&2
    exit 1
  fi
fi

last=$(git tag -l "v$series.*" | sed "s/^v$series\.//" | grep -E '^[0-9]+$' | sort -n | tail -1 || true)
if [ -z "$last" ]; then
  echo "release-version: $series has no release yet, so this is $series.0."
  output "$series.0" true
  exit 0
fi

next="$series.$((last + 1))"
tag="v$series.$last"
if git tag --points-at "$commit" | grep -qE '^v[0-9]+\.[0-9]+\.[0-9]+$'; then
  echo "release-version: $commit is released already."
  output "$next" false
  exit 0
fi
if ! git merge-base --is-ancestor "$tag" "$commit"; then
  echo "release-version: $commit is older than $tag, so it isn't released."
  output "$next" false
  exit 0
fi
shipped=$(git diff --name-only "$tag" "$commit" | grep -Ev "$not_shipped" || true)
if [ -z "$shipped" ]; then
  echo "release-version: nothing that ships changed since $tag."
  output "$next" false
  exit 0
fi
echo "release-version: changed since $tag:"
echo "$shipped" | sed 's/^/  /'
output "$next" true
