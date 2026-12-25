#!/bin/sh
# Puts the version of a release into the program: tools/set-version.sh X.Y.Z
set -eu
cd "$(dirname "$0")/.."
echo "${1:?}" | grep -Exq '[0-9]+\.[0-9]+\.[0-9]+' || { echo "$1 is not X.Y.Z." >&2; exit 1; }
f=crates/protocol/src/lib.rs
sed "s/^pub const VERSION: &str = \".*\";/pub const VERSION: \&str = \"$1\";/" $f > $f.new
grep -Fxq "pub const VERSION: &str = \"$1\";" $f.new
mv $f.new $f
