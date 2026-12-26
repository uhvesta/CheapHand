#!/bin/bash
# Tries pasting on a real Mac: the clipboard as other programs fill it, terminals, and the window.
set -u
export LANG=en_US.UTF-8 LC_ALL=en_US.UTF-8
out=$PWD/seen; mkdir -p "$out"; bin=$PWD/target/debug
lim() { perl -e 'alarm shift; exec @ARGV' "$@"; }
export CHEAPHAND_HOME=$(mktemp -d); work=$(mktemp -d)/shop; mkdir -p "$work"; cd "$work"
sips -s format png -Z 300 /System/Library/CoreServices/DefaultDesktop.heic --out one.png >/dev/null 2>&1
cp one.png "two pictures.png"; echo notes > notes.txt; printf '<img src="x">' > x.html
sips -s format tiff one.png --out one.tiff >/dev/null
clip() { lim 20 osascript -l JavaScript -e '
function run(a) { ObjC.import("AppKit"); const b=$.NSPasteboard.generalPasteboard; b.clearContents;
 if (a[0]=="files") { const l=$.NSMutableArray.array; for (const f of a.slice(1)) l.addObject($.NSURL.fileURLWithPath(f)); b.writeObjects(l); $.NSThread.sleepForTimeInterval(4); return "ok" }
 for (let i=1;i<a.length;i+=2) b.setDataForType($.NSData.dataWithContentsOfFile(a[i+1]), a[i]); $.NSThread.sleepForTimeInterval(4); return "ok" }' "$@" >/dev/null & sleep 1.5; }
has() { lim 20 osascript -l JavaScript -e '
function run() { ObjC.import("AppKit"); const b=$.NSPasteboard.generalPasteboard; const k=$.NSArray.arrayWithObject($.NSClassFromString("NSURL")); const f=b.readObjectsForClassesOptions(k,$.NSDictionary.dictionary); const n=b.propertyListForType("NSFilenamesPboardType");
 return "   on it: "+ObjC.deepUnwrap(b.types).join(" ")+" | files "+(f.isNil()?0:f.count)+" | names "+(n.isNil()?0:n.count)+" | items "+b.pasteboardItems.count }' 2>&1; }
finder() { mkdir -p "$work/copy"; cp "$work/one.png" "$work/two pictures.png" "$work/notes.txt" "$work/copy/"; lim 20 open "$work/copy"; sleep 4; lim 10 open -a Finder; sleep 1; key 'keystroke "a" using command down'; sleep 1; key 'keystroke "c" using command down'; sleep 2; }
key() { lim 20 osascript -e "tell application \"System Events\" to $1" 2>&1; }
show() { # name: a small picture into the log
  lim 20 screencapture -x "$out/$1.png"; sips -s format jpeg -s formatOptions 45 -Z 1100 "$out/$1.png" --out "$out/$1.jpg" >/dev/null 2>&1
  echo "JPEG $1"; base64 -i "$out/$1.jpg" | fold -w 4000; echo "END $1"; }
echo "{\"model\":\"scripted\",\"runtime\":\"$CHEAPHAND_TEST_RUNTIME\",\"provider\":{\"type\":\"openai\",\"base_url\":\"http://127.0.0.1:9\",\"wire_api\":\"completions\",\"api_key_env\":\"NONE_KEY\"}}" > "$CHEAPHAND_HOME/config.json"; export NONE_KEY=none
which tmux >/dev/null || brew install -q tmux >/dev/null 2>&1
T="tmux -u -L t"
echo "== the terminal app in tmux, Ctrl-V"
$T new-session -d -x 110 -y 30 "$bin/cheaphand 2>$out/err; sleep 100"; sleep 8
$T capture-pane -p | tail -8
try() { $T send-keys C-v; sleep 3; echo "-- $1"; $T capture-pane -p | tail -5; for i in 1 2 3 4; do $T send-keys C-u; sleep .2; done; }
clip data public.png one.png; try "a picture"
clip data public.tiff one.tiff; try "TIFF alone"
clip data public.html x.html public.png one.png public.tiff one.tiff; try "as from a browser"
clip files "$work/one.png" "$work/two pictures.png" "$work/notes.txt"; has; try "three files"
finder; show finder; has; try "copied in the Finder"
lim 20 screencapture -c -x; try "a screenshot"
printf hello | pbcopy; try "only text"
$T kill-server; cat "$out/err"
echo "== the window"
("$bin/cheaphand-desktop" >"$out/window.txt" 2>&1 &) ; sleep 15
key 'set frontmost of (first process whose name is "cheaphand-desktop") to true'
finder; has; key 'set frontmost of (first process whose name is "cheaphand-desktop") to true'; sleep 1; key 'keystroke "v" using command down'; sleep 3
lim 20 screencapture -c -x;  key 'keystroke "v" using command down'; sleep 3; show window-files
key 'key code 123'; key 'key code 48'; sleep 2; show window-open
killall cheaphand-desktop; head -5 "$out/window.txt"
echo "== what terminals send"
cat > "$work/raw.command" <<Y
#!/bin/bash
stty raw -echo; printf '\033[?2004h'; cat >> "$work/got"
Y
chmod +x "$work/raw.command"
got() { echo "   $1: $(xxd -p "$work/got" 2>/dev/null | tr -d '\n' | cut -c1-300) $(LC_ALL=C tr -cd '[:print:]' < "$work/got" | cut -c1-200)"; }
one() { echo "-- $1"; rm -f "$work/got"; eval "$2"; sleep 7; [ "$3" = iTerm2 ] && { key "key code 36"; sleep 2; key "key code 36"; sleep 2; }; clip data public.png one.png public.tiff one.tiff
  key "set frontmost of (first process whose name is \"$3\") to true"; sleep 2
  key 'keystroke "v" using command down'; sleep 2; got "Cmd-V, a picture"
  : > "$work/got"; clip files "$work/two pictures.png"; key 'keystroke "v" using command down'; sleep 2; got "Cmd-V, a file"
  : > "$work/got"; clip files "$work/one.png" "$work/two pictures.png"; key 'keystroke "v" using command down'; sleep 2; got "Cmd-V, two files"
  : > "$work/got"; key 'keystroke "v" using control down'; sleep 1; got "Ctrl-V"
  : > "$work/got"; key 'keystroke "m" using option down'; sleep 1; got "Option-M"
  [ -s "$work/got" ] || show "$3"
  killall "$3" cat 2>/dev/null; sleep 1; }
lim 400 brew install -q --cask ghostty iterm2 kitty 2>&1 | tail -3; ls /Applications | grep -iE "ghostty|iterm|kitty"
for a in Ghostty kitty iTerm; do xattr -dr com.apple.quarantine "/Applications/$a.app"; done
one Terminal '(lim 30 open -a Terminal "$work/raw.command" >/dev/null 2>&1 &)' Terminal
one Ghostty '(lim 60 /Applications/Ghostty.app/Contents/MacOS/ghostty -e "$work/raw.command" >/dev/null 2>&1 &)' ghostty
one kitty '(lim 30 open -na kitty --args "$work/raw.command" >/dev/null 2>&1 &)' kitty
one iTerm '(lim 30 open -a iTerm "$work/raw.command" >/dev/null 2>&1 &)' iTerm2
exit 0
