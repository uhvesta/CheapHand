#!/bin/sh
# Builds cheaphand for this machine and packs it for a release: dist/cheaphand-VERSION-PLATFORM.tar.gz
# and its checksum. It publishes nothing.
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/.*VERSION: str = "\(.*\)"/\1/p' runtime/version.blood)
case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) platform=linux-x64 ;;
    Linux-aarch64) platform=linux-arm64 ;;
    Darwin-arm64) platform=darwin-arm64 ;;
    Darwin-x86_64) platform=darwin-x64 ;;
    *) echo "There is no Copilot runtime for $(uname -sm)." >&2; exit 1 ;;
esac
name="cheaphand-$version-$platform"
mkdir -p "dist/$name"
blood build cheaphand.cli.main -o "dist/$name/cheaphand"
strip "dist/$name/cheaphand" 2>/dev/null || true
# A Mac runs only signed programs; this signs it for itself, which is no developer's signature.
[ "$(uname -s)" = Darwin ] && codesign --force --sign - "dist/$name/cheaphand"
cp README.md LICENSE THIRD-PARTY-NOTICES.md "dist/$name/"
# The program holds parts of Blood, whose license and notices have to come along.
mkdir -p "dist/$name/licenses/blood"
blood_dir=$(dirname "$(realpath "$(command -v blood)")")
for f in LICENSE THIRD-PARTY-NOTICES.md UNICODE-LICENSE.txt; do cp "$blood_dir/$f" "dist/$name/licenses/blood/"; done
"dist/$name/cheaphand" --version
tar -czf "dist/$name.tar.gz" -C dist "$name"
if command -v sha256sum >/dev/null; then sum=sha256sum; else sum="shasum -a 256"; fi
(cd dist && $sum "$name.tar.gz" | tee "$name.tar.gz.sha256")
