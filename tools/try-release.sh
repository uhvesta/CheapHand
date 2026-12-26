#!/usr/bin/env bash
# Installs packed files with Homebrew, as a person would, and starts the program with nobody signed
# in. A release is published only once this passes on Linux.
#
#   tools/try-release.sh FOLDER VERSION
#
# It installs cheaphand on this machine from a tap of its own, cheaphand/try. It publishes nothing.
set -euo pipefail
folder=$(cd "${1:?}" && pwd)
version=${2:?}
tools=$(cd "$(dirname "$0")" && pwd)
export HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1 HOMEBREW_NO_ENV_HINTS=1
# Whoever is signed in here isn't: cheaphand takes a sign-in from any of these.
unset GH_TOKEN GITHUB_TOKEN COPILOT_GITHUB_TOKEN

step() { echo "== $*"; }

step "What is in the archives"
for file in "$folder"/*.tar.gz; do
  tar -tzf "$file" > /tmp/names
  for paper in LICENSE THIRD-PARTY-NOTICES.md LICENSES-OF-CRATES.txt; do
    grep -q "/$paper\$" /tmp/names || { echo "$(basename "$file") has no $paper." >&2; exit 1; }
  done
done

step "Install it"
brew tap-new --no-git cheaphand/try > /dev/null
python3 "$tools/tap.py" "$version" "$folder" "$(brew --repository cheaphand/try)" "file://$folder"
brew trust cheaphand/try 2>/dev/null || true
# It takes programs that Homebrew builds from source on an Intel Mac, which takes half an hour.
if [ "$(uname)" = Linux ]; then brew style cheaphand/try; fi
brew install cheaphand/try/cheaphand
brew test cheaphand/try/cheaphand
cheaphand=$(command -v cheaphand)
[ "$("$cheaphand" --version)" = "cheaphand $version" ]

home=$(mktemp -d)
export GH_CONFIG_DIR="$home/gh"

step "Set it up without npm"
mkdir -m 700 "$home/bare"
CHEAPHAND_HOME="$home/bare" PATH=/usr/bin:/bin "$cheaphand" setup

step "Set it up, and look for what is missing"
export CHEAPHAND_HOME="$home/cheaphand"
mkdir -m 700 "$CHEAPHAND_HOME"
"$cheaphand" setup
"$cheaphand" doctor | tee "$home/doctor" || true
# The sign-in, and nothing else.
[ "$(grep -c '^  FIX ' "$home/doctor")" = 1 ]
grep -q 'FIX .*no GitHub sign-in' "$home/doctor"

step "Open it"
cd "$home"
"$tools/opens.py" 60 "No GitHub sign-in was found" "$cheaphand"
"$cheaphand" stop

step "Ask it something"
if "$cheaphand" -p hello > "$home/answer" 2>&1; then
  echo "It answered with nobody signed in." >&2
  exit 1
fi
cat "$home/answer"
grep -q "not signed in" "$home/answer"
if grep -q "panicked at" "$home/answer"; then exit 1; fi
"$cheaphand" stop || true
step "cheaphand $version installs and starts"
