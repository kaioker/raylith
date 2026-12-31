#!/bin/sh
# Installs Raylith Editor on a Mac, or updates it, from the newest release on GitHub:
#
#   gh api repos/kaioker/raylith/contents/install.sh -H "Accept: application/vnd.github.raw" | sh
#
# What's installed isn't touched until the download has passed its checks: the checksum
# it was released with, macOS's own check of the app, and that it's Raylith. Then the new
# copy is swapped in; if that fails, the old one goes back.
#
# RAYLITH_INSTALL_DIR puts it somewhere other than /Applications.
set -eu

repo=kaioker/raylith
apps=${RAYLITH_INSTALL_DIR:-/Applications}
app="$apps/Raylith Editor.app"
staged="$apps/.Raylith Editor.app.new"
previous="$apps/.Raylith Editor.app.old"
tmp=$(mktemp -d)
disk="$tmp/disk"

clean_up() {
	if [ -d "$disk" ]; then hdiutil detach -quiet "$disk" 2>/dev/null || true; fi
	rm -rf "${tmp:?}" "${staged:?}"
}
trap clean_up EXIT
trap 'exit 1' HUP INT TERM

fail() {
	echo "Raylith wasn't installed: $1" >&2
	exit 1
}

# fetch NAME: a file of the newest release, into $tmp. While the repository is private
# only the GitHub CLI, signed in, can.
fetch() {
	if command -v gh >/dev/null && gh auth status >/dev/null 2>&1; then
		gh release download --repo "$repo" --pattern "$1" --dir "$tmp"
	else
		curl -fL --progress-bar -o "$tmp/$1" "https://github.com/$repo/releases/latest/download/$1"
	fi
}

is_sound() { codesign --verify --deep --strict "$1" 2>/dev/null; }
about() { /usr/libexec/PlistBuddy -c "Print :$1" "$2/Contents/Info.plist" 2>/dev/null; }

[ "$(uname -s)" = Darwin ] || fail "this installer is for macOS. On Linux, build it from the source: see the README."
[ -d "$apps" ] && [ -w "$apps" ] || fail "you can't write to $apps (an administrator's account can)."
arch=$(uname -m)
# a terminal running under Rosetta says x86_64 on Apple silicon too
if [ "$(sysctl -n hw.optional.arm64 2>/dev/null || true)" = 1 ]; then arch=arm64; fi
if [ "$arch" = x86_64 ]; then arch=amd64; fi

fetch SHA256SUMS || fail "couldn't get the release. The repository is private: install the GitHub CLI (brew install gh), sign in with 'gh auth login', and run this again."
image=$(awk -v end="-$arch.dmg" 'substr($2, length($2) - length(end) + 1) == end { print $2; exit }' "$tmp/SHA256SUMS")
[ -n "$image" ] || fail "the newest release has no build for this kind of Mac ($arch)."
case $image in */*) fail "the release's list of files is damaged." ;; esac

echo "Downloading $image…"
fetch "$image" || fail "the download didn't finish."
(cd "$tmp" && grep -F "  $image" SHA256SUMS | shasum -a 256 -c - >/dev/null 2>&1) || fail "the download is damaged (its checksum is wrong)."

mkdir "$disk"
hdiutil attach -quiet -nobrowse -readonly -noautoopen -mountpoint "$disk" "$tmp/$image" 2>/dev/null || fail "the download couldn't be opened."
new="$disk/Raylith Editor.app"
[ "$(about CFBundleIdentifier "$new")" = com.raylith.editor ] || fail "the download isn't Raylith."

# copied in beside the installed one, so that swapping them is two renames
rm -rf "${staged:?}"
ditto "$new" "$staged" || fail "it couldn't be copied to $apps."
is_sound "$staged" || fail "the downloaded app is damaged."

rm -rf "${previous:?}"
if [ -e "$app" ]; then mv "$app" "$previous" || fail "the installed Raylith couldn't be moved aside."; fi
if ! mv "$staged" "$app"; then
	if [ -e "$previous" ]; then mv "$previous" "$app"; fi
	fail "it couldn't be put in $apps."
fi
rm -rf "${previous:?}"

echo "Installed Raylith Editor $(about CFBundleShortVersionString "$app") in $apps."
if pgrep -xq raylith; then echo "Raylith is open: quit it and open it again to use this version."; fi
