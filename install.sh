#!/bin/sh
# Installs Raylith Editor on a Mac, or updates it, from the newest release on GitHub:
#
#   curl -fsSL https://raw.githubusercontent.com/kaioker/raylith/main/install.sh | sh
#
# What's installed isn't touched until the download has passed its checks: that the list
# of checksums is signed with Raylith's release key, the download's own checksum, macOS's
# check of the app, and that it's Raylith. Then the new copy is swapped in; if that
# fails, the old one goes back. Raylith updates itself with its own copy of this.
#
# RAYLITH_INSTALL_DIR puts it somewhere other than /Applications.
# RAYLITH_INSTALL_VERSION installs that version (26.53.28) and not the newest.
set -eu

repo=kaioker/raylith
version=${RAYLITH_INSTALL_VERSION:-}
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

releases="https://github.com/$repo/releases"
case $version in
"") from="$releases/latest/download" ;;
*[!0-9.]*) fail "\"$version\" isn't a version." ;;
*) from="$releases/download/v$version" ;;
esac

# fetch NAME HOW: a file of the release, into $tmp; HOW is how curl shows it's coming.
# One that stalls for a minute is given up on.
fetch() { curl -fL "$2" --connect-timeout 20 --speed-limit 1000 --speed-time 60 -o "$tmp/$1" "$from/$1"; }

# The public half of Raylith's release key (cargo xtask release-key).
cat >"$tmp/key.pem" <<'KEY'
-----BEGIN PUBLIC KEY-----
MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEI7ux58eAHYsbS5z7LKzpLdKpWAK+
Ivh6bbVBTaR0mgtZUWpv9FUMa0MlpCnTaPVA3dgqj2GjdHeBAS7k+D5igA==
-----END PUBLIC KEY-----
KEY
is_signed() { /usr/bin/openssl dgst -sha256 -verify "$tmp/key.pem" -signature "$tmp/$1.sig" "$tmp/$1" >/dev/null 2>&1; }

is_sound() { codesign --verify --deep --strict "$1" 2>/dev/null; }
about() { /usr/libexec/PlistBuddy -c "Print :$1" "$2/Contents/Info.plist" 2>/dev/null; }

[ "$(uname -s)" = Darwin ] || fail "this installer is for macOS. On Linux, build it from the source: see the README."
[ -d "$apps" ] && [ -w "$apps" ] || fail "you can't write to $apps (an administrator's account can)."
arch=$(uname -m)
# a terminal running under Rosetta says x86_64 on Apple silicon too
if [ "$(sysctl -n hw.optional.arm64 2>/dev/null || true)" = 1 ]; then arch=arm64; fi
if [ "$arch" = x86_64 ]; then arch=amd64; fi

{ fetch SHA256SUMS -sS && fetch SHA256SUMS.sig -sS; } || fail "couldn't get the release. Check your connection to github.com and try again."
is_signed SHA256SUMS || fail "the release isn't signed with Raylith's key, so it may not be genuine."
# the version is in the name, so an old release can't be passed off as the one asked for
image=$(awk -v end="-$version${version:+-}$arch.dmg" 'substr($2, length($2) - length(end) + 1) == end { print $2; exit }' "$tmp/SHA256SUMS")
[ -n "$image" ] || fail "the release has no build for this kind of Mac ($arch)."
case $image in */*) fail "the release's list of files is damaged." ;; esac

echo "Downloading $image…"
fetch "$image" --progress-bar || fail "the download didn't finish."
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
