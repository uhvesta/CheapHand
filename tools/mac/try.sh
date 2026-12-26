#!/usr/bin/env bash
# Marks and copies text in the window on a real Mac: try.sh WINDOW PROGRAM
set -uo pipefail
window=$1 program=$2
export CHEAPHAND_TEST_RUNTIME=~/rt/node_modules/@microsoft/copilot-sdk-darwin-arm64/prebuilds/darwin-arm64/copilot-runtime
export PATH="$(brew --prefix gnu-sed)/libexec/gnubin:$PATH"
export CHEAPHAND_BIN="$program" CHEAPHAND="$program"
mkdir -p pictures
mkfifo hold; sleep 1000 > hold &
target/debug/demo < hold > env.sh 2> demo.log &
for _ in $(seq 60); do grep -q '^$' env.sh && break; sleep 1; done
cat env.sh demo.log
export PATH="$(dirname "$program"):$PATH"
( . ./env.sh; exec "$window" ) > window.log 2>&1 &
sleep 12
./hands cheaphand < tools/mac/script.txt 2>&1 | tee hands.log
cat window.log

