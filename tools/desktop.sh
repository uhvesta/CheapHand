#!/bin/sh
# Builds the window and packs it, with the cheaphand program that it needs, into dist/:
#
#   tools/desktop.sh linux     for this Linux machine, as a .tar.gz
#   tools/desktop.sh macos     cheaphand.app for both kinds of Mac, as a .zip
#
# The one for Macs is built with Bazel and needs no Mac, but rcodesign (cargo install
# apple-codesign) and llvm-lipo. Its signature is of no developer, so macOS asks before it opens it
# the first time. It publishes nothing.
#
# The checks do it in two steps, on several machines at once. The programs of a system are in
# dist/parts/SYSTEM in between, where tools/release.sh puts the cheaphand program too:
#
#   tools/desktop.sh build linux|macos_arm64|macos_x86_64   the window alone
#   tools/desktop.sh pack linux|macos                       what is in dist/parts
set -eu
cd "$(dirname "$0")/.."
: "${BAZEL:=bazel}"
version=$(sed -n 's/^pub const VERSION: &str = "\(.*\)";/\1/p' crates/protocol/src/lib.rs)
if command -v sha256sum >/dev/null; then sum=sha256sum; else sum="shasum -a 256"; fi

usage() {
    sed -n '2,16s/^# \{0,1\}//p' "$0" >&2
    exit 2
}

# The Linux machine that this is.
this_linux() {
    machine=$(uname -m)
    case $machine in
        x86_64) system=linux_x86_64 ;;
        aarch64 | arm64) system=linux_arm64 machine=aarch64 ;;
        *) echo "There is no window for $machine." >&2; exit 2 ;;
    esac
}

program() {
    # shellcheck disable=SC2086 # It may be a command with arguments.
    $BAZEL build --config=release --config="$1" //crates/cli:cheaphand
    mkdir -p "dist/parts/$1"
    cp -fL bazel-bin/crates/cli/cheaphand "dist/parts/$1/"
}

build() {
    case $1 in
        linux)
            this_linux
            cargo build --profile dist --locked -p cheaphand-desktop
            mkdir -p "dist/parts/$system"
            cp -f "${CARGO_TARGET_DIR:-target}/dist/cheaphand-desktop" "dist/parts/$system/"
            ;;
        macos_arm64 | macos_x86_64)
            # shellcheck disable=SC2086
            $BAZEL build --config=release --config="$1" //crates/desktop:cheaphand-desktop
            mkdir -p "dist/parts/$1"
            cp -fL bazel-bin/crates/desktop/cheaphand-desktop "dist/parts/$1/"
            ;;
        *) usage ;;
    esac
}

papers() {
    cp README.md LICENSE THIRD-PARTY-NOTICES.md "$2/"
    cp crates/desktop/fonts/OFL.txt "$2/LICENSE-OF-FONTS.txt"
    python3 tools/licenses.py "$1" > "$2/LICENSES-OF-CRATES.txt"
    python3 tools/licenses.py "$1" cheaphand-desktop > "$2/LICENSES-OF-CRATES-desktop.txt"
}

pack() {
    case $1 in
        linux)
            this_linux
            name="cheaphand-desktop-$version-$system"
            rm -rf "dist/$name"
            mkdir -p "dist/$name"
            cp -f "dist/parts/$system/cheaphand" "dist/parts/$system/cheaphand-desktop" "dist/$name/"
            chmod 755 "dist/$name/cheaphand" "dist/$name/cheaphand-desktop"
            cp crates/desktop/bundle/cheaphand.desktop "dist/$name/"
            cp crates/desktop/bundle/icon.png "dist/$name/cheaphand.png"
            papers "$machine-unknown-linux-gnu" "dist/$name"
            tar -czf "dist/$name.tar.gz" -C dist "$name"
            file="$name.tar.gz"
            ;;
        macos)
            lipo=$(command -v llvm-lipo || ls /usr/bin/llvm-lipo-* 2>/dev/null | sort -V | tail -n 1)
            [ -n "$lipo" ] && command -v rcodesign >/dev/null || {
                echo "It takes llvm-lipo and rcodesign." >&2
                exit 1
            }
            name="cheaphand-desktop-$version-macos"
            app="dist/$name/cheaphand.app"
            rm -rf "dist/$name"
            mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
            for program in cheaphand cheaphand-desktop; do
                "$lipo" -create -output "$app/Contents/MacOS/$program" \
                    "dist/parts/macos_arm64/$program" "dist/parts/macos_x86_64/$program"
                chmod 755 "$app/Contents/MacOS/$program"
            done
            sed "s/VERSION/$version/g" crates/desktop/bundle/Info.plist > "$app/Contents/Info.plist"
            cp crates/desktop/bundle/icon.icns "$app/Contents/Resources/icon.icns"
            papers aarch64-apple-darwin "$app/Contents/Resources"
            rcodesign sign "$app"
            rm -f "dist/$name.zip"
            (cd "dist/$name" && zip -qry "../$name.zip" cheaphand.app)
            file="$name.zip"
            ;;
        *) usage ;;
    esac
    (cd dist && $sum "$file" | tee "$file.sha256")
    ls -l "dist/$file"
}

case "${1:-} ${2:-}" in
    "linux ")
        this_linux
        program "$system"
        build linux
        pack linux
        ;;
    "macos ")
        for system in macos_arm64 macos_x86_64; do
            program "$system"
            build "$system"
        done
        pack macos
        ;;
    "build "?*) build "$2" ;;
    "pack "?*) pack "$2" ;;
    *) usage ;;
esac
