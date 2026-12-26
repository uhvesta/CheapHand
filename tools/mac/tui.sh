#!/usr/bin/env bash
# Clicks and drags in the released terminal app, inside tmux: tui.sh PROGRAM
set -uo pipefail
export CHEAPHAND_BIN="$1" CHEAPHAND="$1"
export PATH="$(dirname "$1"):$PATH"
mkfifo hold; sleep 1000 > hold &
target/debug/demo < hold > env.sh 2> demo.log &
for _ in $(seq 60); do grep -q '^$' env.sh && break; sleep 1; done
export TMUX_TMPDIR=$PWD
tmux -f /dev/null new-session -d -x 110 -y 40 "bash -c '. ./env.sh; exec \"$CHEAPHAND\"' 2>tui.log"
see() { echo "== $1"; tmux capture-pane -p | sed 's/^/TUI /'; }
mouse() { tmux send-keys -H $(printf '\033[<%d;%d;%d%s' "$1" "$2" "$3" "$4" | od -An -v -tx1); sleep 0.05; }
click() { mouse 0 "$1" "$2" M; mouse 0 "$1" "$2" m; }
row() { tmux capture-pane -p | grep -nF "$1" | head -1 | cut -d: -f1; }
sleep 6
tmux send-keys "fix the coupon" Enter; sleep 6
for _ in 1 2 3; do tmux send-keys 1; sleep 5; done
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
