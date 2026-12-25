#!/bin/sh
# Builds the window and packs it, with the cheaphand program that it needs, into dist/:
#
#   tools/desktop.sh linux     for this Linux machine, as a .tar.gz
#   tools/desktop.sh macos     cheaphand.app for both kinds of Mac, as a .zip
#
# The one for Macs is built with Bazel and needs no Mac, but rcodesign (cargo install
# apple-codesign) and llvm-lipo. Its signature is of no developer, so macOS asks before it opens it
# the first time. It publishes nothing.
set -eu
cd "$(dirname "$0")/.."
: "${BAZEL:=bazel}"
version=$(sed -n 's/^pub const VERSION: &str = "\(.*\)";/\1/p' crates/protocol/src/lib.rs)
if command -v sha256sum >/dev/null; then sum=sha256sum; else sum="shasum -a 256"; fi
papers() {
    cp README.md LICENSE THIRD-PARTY-NOTICES.md "$2/"
    cp crates/desktop/fonts/OFL.txt "$2/LICENSE-OF-FONTS.txt"
    python3 tools/licenses.py "$1" > "$2/LICENSES-OF-CRATES.txt"
    python3 tools/licenses.py "$1" cheaphand-desktop > "$2/LICENSES-OF-CRATES-desktop.txt"
}
mkdir -p dist
case ${1:-} in
    linux)
        machine=$(uname -m)
        case $machine in
            x86_64) system=linux_x86_64 ;;
            aarch64 | arm64) system=linux_arm64 machine=aarch64 ;;
            *) echo "There is no window for $machine." >&2; exit 2 ;;
        esac
        name="cheaphand-desktop-$version-$system"
        rm -rf "dist/$name"
        mkdir -p "dist/$name"
        # shellcheck disable=SC2086 # It may be a command with arguments.
        $BAZEL build --config=release --config="$system" //crates/cli:cheaphand
        cp -fL bazel-bin/crates/cli/cheaphand "dist/$name/cheaphand"
        cargo build --profile dist --locked -p cheaphand-desktop
        cp -f "${CARGO_TARGET_DIR:-target}/dist/cheaphand-desktop" "dist/$name/"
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
        mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "dist/$name/arm64" "dist/$name/x86_64"
        for cpu in arm64 x86_64; do
            # shellcheck disable=SC2086
            $BAZEL build --config=release --config="macos_$cpu" //crates/cli:cheaphand //crates/desktop:cheaphand-desktop
            cp -fL bazel-bin/crates/cli/cheaphand bazel-bin/crates/desktop/cheaphand-desktop "dist/$name/$cpu/"
        done
        for program in cheaphand cheaphand-desktop; do
            "$lipo" -create -output "$app/Contents/MacOS/$program" \
                "dist/$name/arm64/$program" "dist/$name/x86_64/$program"
            chmod 755 "$app/Contents/MacOS/$program"
        done
        rm -rf "dist/$name/arm64" "dist/$name/x86_64"
        sed "s/VERSION/$version/g" crates/desktop/bundle/Info.plist > "$app/Contents/Info.plist"
        cp crates/desktop/bundle/icon.icns "$app/Contents/Resources/icon.icns"
        papers aarch64-apple-darwin "$app/Contents/Resources"
        rcodesign sign "$app"
        (cd "dist/$name" && zip -qry "../$name.zip" cheaphand.app)
        file="$name.zip"
        ;;
    *)
        sed -n '2,9s/^# \{0,1\}//p' "$0" >&2
        exit 2
        ;;
esac
(cd dist && $sum "$file" | tee "$file.sha256")
ls -l "dist/$file"
