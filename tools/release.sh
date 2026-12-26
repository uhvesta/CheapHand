#!/bin/sh
# Builds cheaphand for every system and packs a release of each:
# dist/cheaphand-VERSION-SYSTEM.tar.gz and its checksum. It publishes nothing.
#
# usage: tools/release.sh [SYSTEM]...   (all of them by default; see bazel/platforms)
set -eu
cd "$(dirname "$0")/.."
: "${BAZEL:=bazel}"
version=$(sed -n 's/^pub const VERSION: &str = "\(.*\)";/\1/p' crates/protocol/src/lib.rs)
[ $# -gt 0 ] || set -- linux_x86_64 linux_arm64 macos_arm64 macos_x86_64
if command -v sha256sum >/dev/null; then sum=sha256sum; else sum="shasum -a 256"; fi
for system in "$@"; do
    case $system in
        linux_x86_64) triple=x86_64-unknown-linux-gnu ;;
        linux_arm64) triple=aarch64-unknown-linux-gnu ;;
        macos_arm64) triple=aarch64-apple-darwin ;;
        macos_x86_64) triple=x86_64-apple-darwin ;;
        *) echo "There is no system $system." >&2; exit 2 ;;
    esac
    name="cheaphand-$version-$system"
    # shellcheck disable=SC2086 # It may be a command with arguments.
    $BAZEL build --config=release --config="$system" //crates/cli:cheaphand
    mkdir -p "dist/$name"
    cp -fL bazel-bin/crates/cli/cheaphand "dist/$name/cheaphand"
    chmod 755 "dist/$name/cheaphand"
    # The window is packed with it (tools/desktop.sh).
    mkdir -p "dist/parts/$system"
    cp -f "dist/$name/cheaphand" "dist/parts/$system/"
    cp README.md LICENSE THIRD-PARTY-NOTICES.md "dist/$name/"
    python3 tools/licenses.py "$triple" > "dist/$name/LICENSES-OF-CRATES.txt"
    tar -czf "dist/$name.tar.gz" -C dist "$name"
    (cd dist && $sum "$name.tar.gz" | tee "$name.tar.gz.sha256")
done
