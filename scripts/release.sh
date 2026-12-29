#!/usr/bin/env bash
# Makes a release from this folder: signs it, lets Apple check it, and puts what goes on GitHub in target/release-files.
#
#   scripts/release.sh             makes the files of the version in Cargo.toml
#   scripts/release.sh --publish   puts those files on GitHub. Every Flatline updates itself to them after that
#
# Needs the certificate of the team below in the keychain, and once:
#   xcrun notarytool store-credentials flatline --team-id 7ZBFS4P4K2
set -euo pipefail
cd "$(dirname "$0")/.."

team=7ZBFS4P4K2
login=flatline
repository=Jensderond/flatline
files=target/release-files
app=target/Flatline.app
version=$(sed -n '/^\[workspace.package\]$/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
tag=v$version
notes=docs/releases/$version.md
download=https://github.com/$repository/releases/download/$tag

die() { printf 'release: %s\n' "$*" >&2; exit 1; }

check() {
  [[ -s $notes ]] || die "write what is new in $notes first"
  [[ -z $(git status --porcelain) ]] || die "commit your changes first, so that the release is what is in Git"
}

# Apple looks for malware, and macOS only opens a downloaded app that has passed.
notarize() {
  local answer
  answer=$(xcrun notarytool submit "$1" --keychain-profile "$login" --wait --output-format json)
  [[ $answer == *'"Accepted"'* ]] || die "Apple didn’t accept $1: $answer"
}

make() {
  check
  local identity archive image
  identity=$(security find-identity -v -p codesigning | sed -n "s/.*\"\(Developer ID Application: .*($team)\)\"\$/\1/p" | head -1)
  [[ -n $identity ]] || die "the certificate “Developer ID Application” of team $team isn’t in your keychain"
  xcrun notarytool history --keychain-profile "$login" >/dev/null 2>&1 ||
    die "log in at Apple once: xcrun notarytool store-credentials $login --team-id $team"

  # Only a build with this looks for newer versions of itself.
  FLATLINE_RELEASE=1 FLATLINE_SIGN=$identity scripts/bundle.sh

  rm -rf "$files"
  mkdir -p "$files"
  # Not local: it is cleaned up after this function.
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  ditto -c -k --keepParent "$app" "$work/Flatline.zip"
  notarize "$work/Flatline.zip"
  xcrun stapler staple "$app"

  # For someone who installs it: with a link to Applications next to it.
  image=$files/Flatline.dmg
  mkdir "$work/image"
  ditto "$app" "$work/image/Flatline.app"
  ln -s /Applications "$work/image/Applications"
  hdiutil create -quiet -volname Flatline -srcfolder "$work/image" -fs HFS+ -format ULFO "$image"
  codesign --timestamp --sign "$identity" "$image"
  notarize "$image"
  xcrun stapler staple "$image"

  # For a Flatline that updates itself. Without the extra files that macOS keeps next to a file.
  archive=$files/Flatline-$version.tar.zst
  COPYFILE_DISABLE=1 tar --no-xattrs --no-mac-metadata --uid 0 --gid 0 --zstd --options zstd:compression-level=19 \
    -cf "$archive" -C target Flatline.app
  scripts/release-manifest.py "$version" "$download" "$archive" "$image" "$notes" > "$files/latest.json"

  verify "$work/check"
  printf '\nFlatline %s is ready in %s:\n' "$version" "$files"
  ls -lh "$files"
  printf '\nPublish it with: scripts/release.sh --publish\n'
}

# What came out of the archive and the image has to be what macOS lets through.
verify() {
  local copy mounted=$1/mounted
  mkdir -p "$1/archive" "$mounted"
  tar -xf "$files/Flatline-$version.tar.zst" -C "$1/archive"
  hdiutil attach -quiet -nobrowse -readonly -mountpoint "$mounted" "$files/Flatline.dmg"
  ditto "$mounted/Flatline.app" "$1/image/Flatline.app"
  hdiutil detach -quiet "$mounted"
  for copy in "$1/archive/Flatline.app" "$1/image/Flatline.app"; do
    codesign --verify --strict --deep -R="notarized and certificate leaf[subject.OU] = \"$team\"" "$copy"
    spctl --assess --type execute "$copy"
    [[ $("$copy/Contents/MacOS/flatline" --version) == "flatline $version" ]] || die "$copy is another version"
  done
  ! grep -qaF "$HOME" "$copy/Contents/MacOS/flatline" || die "the program says where this Mac keeps its files"
}

publish() {
  check
  [[ -s $files/latest.json ]] || die "make the files first: scripts/release.sh"
  grep -qF "\"version\": \"$version\"" "$files/latest.json" || die "the files are of another version"
  git fetch --quiet origin
  [[ $(git rev-parse HEAD) == "$(git rev-parse origin/main)" ]] || die "push your commits to main first"
  # All files at once: a release that is seen without latest.json is one that nobody can update to.
  gh release create "$tag" --repo "$repository" --target "$(git rev-parse HEAD)" --title "Flatline $version" \
    --notes-file "$notes" "$files/Flatline.dmg" "$files/Flatline-$version.tar.zst" "$files/latest.json"
}

case "$*" in
  '') make ;;
  --publish) publish ;;
  *) sed -n '2,/^set /s/^# \{0,1\}//p' "${0##*/}" 2>/dev/null || sed -n '2,/^set /s/^# \{0,1\}//p' "scripts/release.sh"; exit 2 ;;
esac
