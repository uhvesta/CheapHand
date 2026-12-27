#!/usr/bin/env bash
# Tries /app in the terminal with the desktop app closed, open behind another one, and for an empty session.
set -uo pipefail
export CHEAPHAND_TEST_RUNTIME=~/rt/node_modules/@microsoft/copilot-sdk-darwin-x64/prebuilds/darwin-x64/copilot-runtime
export PATH="$PWD/bin:$PATH"
export CHEAPHAND_BIN="$PWD/bin/cheaphand" CHEAPHAND="$PWD/bin/cheaphand"
mkdir -p pictures
mkfifo hold; sleep 1000 > hold &
bin/demo < hold > env.sh 2> demo.log &
for _ in $(seq 60); do grep -q '^$' env.sh && break; sleep 1; done
sed 's/\(TOKEN=\).*/\1…/' env.sh; cat demo.log
front() { echo "IN FRONT ($1): $(lsappinfo info -only name "$(lsappinfo front)")"; pgrep -fl cheaphand-desktop; }
pane() { echo "--- terminal $1: $2"; screen -S "$1" -p 0 -X hardcopy "$PWD/$1.txt"; sleep 1; LC_ALL=C grep -a -v '^ *$' "$1.txt" | tail -14; }
start() { TERM=xterm-256color screen -dmS "$1" bash -c '. ./env.sh; stty cols 110 rows 30; cheaphand; echo ended; sleep 100'; sleep 6; }
says() { screen -S "$1" -p 0 -X stuff "$2"; sleep 1; screen -S "$1" -p 0 -X stuff $'\r'; sleep "$3"; }
shot() { ./hands cheaphand <<< "shot pictures/$1.png"; screencapture -x "pictures/$1-screen.png"; }
echo "=== the app is closed"
start one; says one "The coupon is taken off twice. Fix it." 12; pane one before
open -a TextEdit; sleep 3; front "before"
says one "/app" 14; front "app was closed"; pane one after; shot closed
echo "=== the app is open behind another"
start two; pane two before
open -a TextEdit; sleep 3; front "TextEdit again"
says two "/app" 6; front "open behind, empty session"; pane two after; shot behind-empty
open -a TextEdit; sleep 3
says one "/app" 6; front "open behind, first session"; pane one after; shot behind-first
echo "=== a message"
open -a TextEdit; sleep 3
says two "/app Say what the shop does" 10; front "with a message"; pane two after; shot message
echo "=== the app was quit"
osascript -e 'quit app id "dev.cheaphand.desktop"'; sleep 3; pgrep -fl cheaphand-desktop || echo gone
says one "/app" 12; front "after it was quit"; pane one after; shot again
