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

# The terminal app, with the mouse as a terminal tells of it.
pkill -f cheaphand-desktop; sleep 1
export TMUX_TMPDIR=$PWD
tmux -f /dev/null new-session -d -x 110 -y 40 "bash -c '. ./env.sh; exec \"$program\"' 2>tui.log"
see() { echo "== $1"; tmux capture-pane -p | sed 's/^/TUI /'; }
mouse() { tmux send-keys -H $(printf '\033[<%d;%d;%d%s' "$1" "$2" "$3" "$4" | xxd -p | sed 's/../& /g'); sleep 0.05; }
click() { mouse 0 "$1" "$2" M; mouse 0 "$1" "$2" m; }
row() { tmux capture-pane -p | grep -nF "$1" | head -1 | cut -d: -f1; }
sleep 6
tmux send-keys "fix the coupon" Enter; sleep 6
for _ in 1 2 3; do tmux send-keys y; sleep 5; done
see answered
click 8 "$(row 'FAILED. 23')"; sleep 1; see opened
r=$(row 'cart::case_2')
[ -n "$r" ] || r=$(row 'case_')
mouse 0 8 "$r" M; sleep 0.5; echo "pressed: $(tmux capture-pane -p | grep -c 'case_') lines"
mouse 0 8 "$r" m; sleep 1; see "clicked in it at $r"
click 8 "$(row 'FAILED. 23')"; sleep 1
r=$(row 'case_1')
click 9 "$r"; click 9 "$r"; sleep 1; echo "two clicks: $(tmux capture-pane -p | grep -c 'case_') lines, copied $(tmux show-buffer)"
click 9 "$r"; sleep 1; echo "a click after that: $(tmux capture-pane -p | grep -c 'case_') lines"
mouse 0 3 "$r" M; mouse 32 20 "$((r + 1))" M; mouse 0 20 "$((r + 1))" m; sleep 1
echo "a drag: $(tmux capture-pane -p | grep -c 'case_') lines, copied $(tmux show-buffer)"
sleep 1; click 9 "$r"; sleep 1; click 9 "$r"; sleep 1; echo "two slow clicks: $(tmux capture-pane -p | grep -c 'case_') lines"
tmux kill-server; cat tui.log
