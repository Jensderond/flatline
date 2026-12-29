#!/usr/bin/env bash
# Builds Flatline from this folder and installs it. Run it again to update.
#
#   ./install.sh                      the app in /Applications, the `flatline` command on your PATH
#   ./install.sh --uninstall          removes both, and keeps your pinned requests
#   ./install.sh --uninstall --pins   removes your pinned requests and saved sets too
#
#   FLATLINE_APPS=/some/dir   put the app here
#   FLATLINE_BIN=/some/dir    put the command here
#
# To uninstall from folders that you chose, give them again.
set -euo pipefail

id=nl.jensderond.flatline
data="$HOME/Library/Application Support/Flatline"
program=Contents/MacOS/flatline
skill="$HOME/.claude/skills/flatline" # from `flatline skill --install`

die() { printf 'flatline: %s\n' "$*" >&2; exit 1; }
usage() { sed -n '2,/^set /s/^# \{0,1\}//p' "${0##*/}"; } # `main` goes to this folder first
have() { command -v "$1" >/dev/null 2>&1; }
# Whether this folder is there, or can be made, and takes files.
writable() {
  if [[ -d $1 ]]; then [[ -w $1 ]]; else [[ $1 != / ]] && writable "$(dirname "$1")"; fi
}
on_path() { case ":$PATH:" in *":$1:"*) ;; *) return 1 ;; esac; }
is_our_app() { [[ $(plutil -extract CFBundleIdentifier raw "$1/Contents/Info.plist" 2>/dev/null) == "$id" ]]; }
is_our_command() { [[ -f $1 ]] && grep -qF "/Flatline.app/$program' \"\$@\"" "$1"; }
# Not through a link, which can lead to the source of the skill.
is_our_skill() { [[ ! -L $skill && ! -L $skill/SKILL.md && -f $skill/SKILL.md ]] && grep -qx 'name: flatline' "$skill/SKILL.md"; }
is_open() { have lsof && [[ -n $(lsof -t "$1/$program" 2>/dev/null) ]]; }
short() { printf '%s' "${1/#"$HOME"/~}"; }

check_tools() {
  [[ $(uname -s) == Darwin ]] || die "this is a Mac app, and this isn’t a Mac"
  [[ $(sysctl -n hw.optional.arm64 2>/dev/null) == 1 ]] || die "needs a Mac with Apple Silicon"
  (($(sw_vers -productVersion | cut -d . -f 1) >= 13)) || die "needs macOS 13 or newer"
  xcode-select -p >/dev/null 2>&1 ||
    die "needs Apple’s command line tools. Install them with: xcode-select --install"
  have cargo && have rustup ||
    die "needs Rust with rustup. Install it from https://rustup.rs, open a new terminal and try again"
  local host need found
  host=$(rustc -vV | sed -n 's/^host: //p')
  [[ $host == aarch64-apple-darwin ]] ||
    die "your Rust makes programs for $host. Switch with: rustup default stable-aarch64-apple-darwin"
  need=$(sed -n 's/^rust-version = "\(.*\)"$/\1/p' Cargo.toml)
  found=$(rustc --version | cut -d ' ' -f 2)
  [[ $(printf '%s\n%s\n' "$need" "$found" | sort -V | head -1) == "$need" ]] ||
    die "needs Rust $need or newer, and you have $found. Update it with: rustup update stable"
}

choose_apps() {
  if [[ -n ${FLATLINE_APPS:-} ]]; then
    printf '%s' "$FLATLINE_APPS"
  elif [[ -w /Applications ]]; then
    printf /Applications
  else
    printf '%s' "$HOME/Applications"
  fi
}

# Folders for the command, best first. Rust puts the last one on your PATH.
bins() { printf '%s\n' "$HOME/.local/bin" /usr/local/bin "$HOME/.cargo/bin"; }

choose_bin() {
  local bin
  if [[ -n ${FLATLINE_BIN:-} ]]; then
    printf '%s' "$FLATLINE_BIN"
    return
  fi
  while read -r bin; do
    if on_path "$bin" && writable "$bin"; then
      printf '%s' "$bin"
      return
    fi
  done < <(bins)
  printf '%s' "$HOME/.local/bin"
}

install() {
  local apps bin app command before='' open=''
  check_tools
  apps=$(choose_apps)
  bin=$(choose_bin)
  [[ $apps == /* && $bin == /* ]] || die "FLATLINE_APPS and FLATLINE_BIN need a whole path, from / on"
  [[ $apps != *\'* ]] || die "$apps has a ' in it. Choose another folder with FLATLINE_APPS"
  app=$apps/Flatline.app
  command=$bin/flatline
  # Say it before the build, not after it.
  writable "$apps" || die "can’t write in $apps. Choose another folder with FLATLINE_APPS"
  writable "$bin" || die "can’t write in $bin. Choose another folder with FLATLINE_BIN"
  if [[ -e $app ]] && ! is_our_app "$app"; then
    die "$app is another app. Move it away, or choose another folder with FLATLINE_APPS"
  fi
  if [[ -e $command || -L $command ]] && ! is_our_command "$command"; then
    die "$command is another program. Move it away, or choose another folder with FLATLINE_BIN"
  fi
  if [[ -e $app ]]; then before=$("$app/$program" --version 2>/dev/null || echo 'an older version'); fi

  printf 'Building Flatline. The first time takes some minutes and downloads its source code.\n\n'
  scripts/bundle.sh

  mkdir -p "$apps" "$bin"
  # Next to its place first, so that what works now stays until the new one is complete.
  new=$apps/.Flatline.app.new
  rm -rf "$new"
  trap 'rm -rf "$new"' EXIT
  ditto target/Flatline.app "$new"
  if [[ -e $app ]]; then
    if is_open "$app"; then open=1; fi
    rm -rf "$app"
  fi
  mv "$new" "$app"
  # Not a link: started through one, macOS doesn’t see that it is this app, and gives it no icon.
  printf "#!/bin/sh\nexec '%s' \"\$@\"\n" "$app/$program" > "$command"
  chmod 755 "$command"

  printf '\nInstalled %s in %s%s\n' "$("$command" --version)" "$(short "$app")" "${before:+, instead of $before}"
  printf 'The command is %s\n' "$(short "$command")"
  # Only when it was installed before: it is in the settings of another program.
  if is_our_skill; then "$command" skill --install >/dev/null && printf 'Updated the skill in %s\n' "$(short "$skill")"; fi
  if [[ -n $open ]]; then
    printf 'Flatline is still open with the version before this one. Quit it and open it again.\n'
  fi
  if ! on_path "$bin"; then
    printf 'That folder isn’t on your PATH. Add this line to ~/.zshrc and open a new terminal:\n\n  export PATH="%s:$PATH"\n' "$bin"
  elif [[ $(command -v flatline) != "$command" ]]; then
    printf 'Typing flatline starts another program: %s\n' "$(command -v flatline)"
  fi
}

uninstall() {
  local with_pins=$1 found='' app command place
  while read -r place; do
    app=$place/Flatline.app
    if is_our_app "$app"; then
      if is_open "$app"; then die "Flatline is open, or \`flatline web\` is running. Stop it first"; fi
      rm -rf "$app"
      printf 'Removed %s\n' "$(short "$app")"
      found=1
    fi
  done < <(if [[ -n ${FLATLINE_APPS:-} ]]; then echo "$FLATLINE_APPS"; else printf '%s\n' /Applications "$HOME/Applications"; fi)
  while read -r place; do
    command=$place/flatline
    if is_our_command "$command"; then
      rm "$command"
      printf 'Removed %s\n' "$(short "$command")"
      found=1
    fi
  done < <(if [[ -n ${FLATLINE_BIN:-} ]]; then echo "$FLATLINE_BIN"; else bins; fi)
  if is_our_skill; then
    rm "$skill/SKILL.md"
    rmdir "$skill" 2>/dev/null || true
    printf 'Removed the skill in %s\n' "$(short "$skill")"
    found=1
  fi
  if [[ -z $found ]]; then printf 'Flatline isn’t installed.\n'; fi
  if [[ ! -d $data/pins && ! -d $data/sets ]]; then return; fi
  if [[ -n $with_pins ]]; then
    rm -rf "$data/pins" "$data/sets"
    rmdir "$data" 2>/dev/null || true
    printf 'Removed your pinned requests and saved sets in %s\n' "$(short "$data")"
  else
    printf 'Your pinned requests and saved sets are still in %s\n' "$(short "$data")"
  fi
}

main() {
  cd "$(dirname "$0")"
  case "$*" in
    '') install ;;
    --uninstall) uninstall '' ;;
    '--uninstall --pins' | '--pins --uninstall') uninstall 1 ;;
    -h | --help) usage ;;
    *)
      printf 'flatline: there is no “%s” here\n\n' "$*" >&2
      usage >&2
      exit 2
      ;;
  esac
}

main "$@"
