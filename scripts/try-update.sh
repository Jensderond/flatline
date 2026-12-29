#!/usr/bin/env bash
# Tries out how Flatline updates itself, with builds of this folder in temporary folders: with the button in the window,
# by quitting, with `flatline web`, and with an app of another maker, which has to be refused. Without GitHub and without
# Apple's check. Opens a few windows. Needs a “Developer ID” certificate, and what scripts/bundle.sh made.
set -euo pipefail
cd "$(dirname "$0")/.."

team=7ZBFS4P4K2
identity=$(security find-identity -v -p codesigning | sed -n "s/.*\"\(Developer ID Application: .*($team)\)\"\$/\1/p" | head -1)
all=$(mktemp -d)
trap 'rm -rf "$all"' EXIT

[[ -d target/Flatline.app ]] || { echo 'run scripts/bundle.sh first'; exit 1; }
FLATLINE_RELEASE=1 cargo build --locked -p flatline

# bundle <folder> <version> <signed by>
bundle() {
  local key
  ditto target/Flatline.app "$1/Flatline.app"
  cp target/debug/flatline "$1/Flatline.app/Contents/MacOS/flatline"
  for key in CFBundleShortVersionString CFBundleVersion; do
    plutil -replace "$key" -string "$2" "$1/Flatline.app/Contents/Info.plist"
  done
  codesign --force --options runtime --timestamp=none --sign "$3" "$1/Flatline.app" 2>/dev/null
}
# release <folder> <signed by>
release() {
  mkdir -p "$1/app"
  bundle "$1/app" 9.9.9 "$2"
  COPYFILE_DISABLE=1 tar --no-xattrs --no-mac-metadata --uid 0 --gid 0 --zstd -cf "$1/new.tar.zst" -C "$1/app" Flatline.app
}

# try <name> <port> <release>: a Flatline 0.0.1 of its own, with its own home and server.
try() {
  local name=$1 port=$2 site
  work=$all/$name
  site=$work/site/Jensderond/flatline/releases/latest/download
  program=$work/apps/Flatline.app/Contents/MacOS/flatline
  updates=$work/home/Library/Caches/nl.jensderond.flatline/Updates
  address=http://127.0.0.1:$port
  mkdir -p "$site" "$work/home/Library/Caches" "$work/apps"
  bundle "$work/apps" 0.0.1 "$identity"
  ln "$3/new.tar.zst" "$site/new.tar.zst"
  echo New > "$work/notes"
  scripts/release-manifest.py 9.9.9 "$address/Jensderond/flatline/releases/latest/download" \
    "$site/new.tar.zst" "$site/new.tar.zst" "$work/notes" > "$site/latest.json"
  running=()
  trap 'kill "${running[@]}" 2>/dev/null || true' EXIT
  python3 -m http.server "$port" --bind 127.0.0.1 -d "$work/site" >/dev/null 2>"$work/served" &
  running+=($!)
  "$name"
}
start() { # <variable=value or nothing> [word...]
  env HOME="$work/home" FLATLINE_RELEASES_AT="$address" "$@" >>"$work/log" 2>&1 &
  started=$!
  running+=("$started")
}
until_true() { # <seconds> <command...>
  local left=$(($1 * 5)); shift
  until "$@"; do ((left-- > 0)) || return 1; sleep 0.2; done
}
is_new() { [[ $(plutil -extract CFBundleShortVersionString raw "$work/apps/Flatline.app/Contents/Info.plist" 2>/dev/null) == 9.9.9 ]]; }
is_ready() { [[ -s $updates/staged-bundle.json ]] && grep -q 9.9.9 "$updates/updater-store.json" 2>/dev/null; }
is_gone() { ! kill -0 "$1" 2>/dev/null; }
others() { pgrep -f "$program" | grep -vx "$1"; }
# By its process, because your own Flatline has the same name.
quit() { swift -e "import AppKit; NSRunningApplication(processIdentifier: $1)?.terminate()"; }
fail() { echo "FAILED: $1"; cat "$work/log" "$updates/apply.log" 2>/dev/null || true; exit 1; }

in_the_browser() {
  start "$program" web --no-open --port 41791
  until_true 60 is_new || fail 'flatline web puts it in place'
  until_true 5 grep -q 'Flatline 9.9.9 is in place' "$work/log" || fail 'and says so'
  ! is_gone "$started" || fail 'and goes on'
  echo 'ok: flatline web puts the new version in place'
}

by_quitting() {
  start FLATLINE_OPENED=1 "$program"
  until_true 60 is_ready || fail 'the window downloads it'
  ! is_new || fail 'but leaves the app as it is while it is open'
  quit "$started"
  until_true 20 is_gone "$started" || fail 'it quits'
  until_true 20 is_new || fail 'quitting puts it in place'
  sleep 2
  ! others 0 >/dev/null || fail 'and nothing opens again'
  echo 'ok: quitting puts the new version in place'
}

with_the_button() {
  local web next
  # On a release that isn't there, so that it only stands by.
  start FLATLINE_RELEASES_AT=http://127.0.0.1:9 "$program" web --no-open --port 41792
  web=$started
  start FLATLINE_OPENED=1 FLATLINE_PRESS_UPDATE=1 "$program"
  until_true 60 is_new || fail 'the button puts it in place'
  until_true 20 is_gone "$started" || fail 'the old one goes'
  until_true 20 others "$web" >/dev/null || fail 'the new one opens'
  next=$(others "$web" | head -1)
  running+=("$next")
  sleep 6
  ! is_gone "$next" || fail 'and stays open'
  ! is_gone "$web" || fail 'flatline web still runs'
  is_new || fail 'and the new version stays'
  echo 'ok: the button restarts with the new version, and flatline web goes on'
}

of_a_stranger() {
  start FLATLINE_OPENED=1 "$program"
  until_true 60 grep -q 'GET .*new.tar.zst.* 200' "$work/served" || fail 'it is downloaded'
  sleep 5
  ! is_ready && ! is_new || fail 'an app that isn’t signed by us is refused'
  quit "$started"
  until_true 20 is_gone "$started" || fail 'it quits'
  sleep 2
  ! is_new || fail 'also when quitting'
  echo 'ok: an app that isn’t signed by us is refused'
}

release "$all/ours" "$identity" & ours=$!
release "$all/theirs" - & theirs=$!
wait "$ours" "$theirs"
tries=()
(try in_the_browser 41801 "$all/ours") & tries+=($!)
(try by_quitting 41802 "$all/ours") & tries+=($!)
(try with_the_button 41803 "$all/ours") & tries+=($!)
(try of_a_stranger 41804 "$all/theirs") & tries+=($!)
failed=0
for one in "${tries[@]}"; do wait "$one" || failed=1; done
exit "$failed"
