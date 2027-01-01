#!/bin/sh
# Installs Raylith Editor on a Mac or Linux, or updates it, from the newest release on GitHub:
#
#   curl -fsSL https://raw.githubusercontent.com/kaioker/raylith/main/install.sh | sh
#
# What's installed isn't touched until the download has passed its checks: that the list
# of checksums is signed with Raylith's release key, the download's own checksum, and that
# it's Raylith and runs here. Then the new copy is swapped in; if that fails, the old one
# goes back. Raylith updates itself with its own copy of this. Windows has install.ps1.
#
# Where it goes, all of it:
#   Mac     /Applications/Raylith Editor.app
#   Linux   ~/.local/share/raylith-editor                           the app
#           ~/.local/share/applications/com.raylith.editor.desktop  its place in the menu
#           ~/.local/bin/raylith                                    a link, for the terminal
# To take it off Linux again: sh ~/.local/share/raylith-editor/install.sh remove
#
# RAYLITH_INSTALL_DIR puts the app somewhere other than /Applications or ~/.local/share.
# RAYLITH_INSTALL_VERSION installs that version (26.53.28) and not the newest.
set -eu

repo=kaioker/raylith
version=${RAYLITH_INSTALL_VERSION:-}

fail() {
	echo "Raylith wasn't installed: $1" >&2
	exit 1
}

case $(uname -s) in
Darwin)
	os=mac
	name="Raylith Editor.app"
	apps=${RAYLITH_INSTALL_DIR:-/Applications}
	openssl=/usr/bin/openssl
	;;
Linux)
	os=linux
	name=raylith-editor
	data=${XDG_DATA_HOME:-$HOME/.local/share}
	apps=${RAYLITH_INSTALL_DIR:-$data}
	openssl=openssl
	menu="$data/applications/com.raylith.editor.desktop"
	link="$HOME/.local/bin/raylith"
	;;
*) fail "this installer is for macOS and Linux. Windows has its own: see https://github.com/$repo#install" ;;
esac
app="$apps/$name"
staged="$apps/.$name.new"
previous="$apps/.$name.old"

# is_our_link: whether `raylith` in the terminal is the link made here
is_our_link() { [ -L "$link" ] && [ "$(readlink "$link")" = "$app/raylith" ]; }

if [ "${1:-}" = remove ]; then
	[ $os = linux ] || { echo "On a Mac, drag Raylith Editor from Applications to the Trash." >&2; exit 1; }
	[ -f "$app/raylith" ] || { echo "Raylith isn't in $apps." >&2; exit 1; }
	if is_our_link; then rm "$link"; fi
	rm -rf "${app:?}" "${menu:?}"
	echo "Removed Raylith Editor. Your settings are still in ${XDG_CONFIG_HOME:-$HOME/.config}/Raylith."
	exit 0
fi

tmp=$(mktemp -d)
disk="$tmp/disk"

clean_up() {
	if [ -d "$disk" ]; then hdiutil detach -quiet "$disk" 2>/dev/null || true; fi
	rm -rf "${tmp:?}" "${staged:?}"
}
trap clean_up EXIT
trap 'exit 1' HUP INT TERM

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
is_signed() { "$openssl" dgst -sha256 -verify "$tmp/key.pem" -signature "$tmp/$1.sig" "$tmp/$1" >/dev/null 2>&1; }
check_sums() { if command -v sha256sum >/dev/null; then sha256sum -c -; else shasum -a 256 -c -; fi; }

about() { /usr/libexec/PlistBuddy -c "Print :$1" "$2/Contents/Info.plist" 2>/dev/null; }

# stage_mac, stage_linux: the download, out of its package and into $staged, beside the
# installed one so that swapping them is two renames
stage_mac() {
	mkdir "$disk"
	hdiutil attach -quiet -nobrowse -readonly -noautoopen -mountpoint "$disk" "$tmp/$1" 2>/dev/null || fail "the download couldn't be opened."
	[ "$(about CFBundleIdentifier "$disk/$name")" = com.raylith.editor ] || fail "the download isn't Raylith."
	ditto "$disk/$name" "$staged" || fail "it couldn't be copied to $apps."
	codesign --verify --deep --strict "$staged" 2>/dev/null || fail "the downloaded app is damaged."
}
stage_linux() {
	mkdir "$staged" && tar -xzf "$tmp/$1" -C "$staged" --strip-components=1 || fail "it couldn't be unpacked in $apps."
	[ -x "$staged/raylith" ] && [ -x "$staged/raylithd" ] || fail "the download isn't Raylith."
	gaps=$(ldd "$staged/raylith" 2>&1 | grep -e '=> not found' -e 'GLIBC.* not found' || true)
	case $gaps in
	"") ;;
	*GLIBC*) fail "this Linux is too old for it: it needs one from 2022 or later (glibc 2.35)." ;;
	*) fail "it needs libraries this computer doesn't have: $(echo "$gaps" | awk '{ printf "%s%s", sep, $1; sep = ", " }'). Install them with your package manager and try again." ;;
	esac
}

# add_to_menu: the two things outside the app's folder, on Linux
add_to_menu() {
	mkdir -p "${menu%/*}" "${link%/*}"
	cat >"$menu" <<-ENTRY
		[Desktop Entry]
		Type=Application
		Name=Raylith Editor
		Comment=Coding agents on the machines your code lives on
		Exec="$app/raylith"
		Icon=$app/icon.png
		StartupWMClass=com.raylith.editor
		Categories=Development;IDE;
	ENTRY
	# someone else's `raylith` stays theirs
	if is_our_link || [ ! -e "$link" ]; then ln -sf "$app/raylith" "$link"; fi
}

if [ $os = linux ]; then
	for tool in curl tar openssl; do command -v $tool >/dev/null || fail "it needs $tool: install that with your package manager and try again."; done
	mkdir -p "$apps" 2>/dev/null || true
fi
[ -d "$apps" ] && [ -w "$apps" ] || fail "you can't write to $apps$([ $os = linux ] || echo " (an administrator's account can)")."

arch=$(uname -m)
case $arch in x86_64) arch=amd64 ;; aarch64) arch=arm64 ;; esac
# a terminal running under Rosetta says x86_64 on Apple silicon too
if [ $os = mac ] && [ "$(sysctl -n hw.optional.arm64 2>/dev/null || true)" = 1 ]; then arch=arm64; fi
if [ $os = mac ]; then kind="$arch.dmg"; else kind="linux-$arch.tar.gz"; fi

{ fetch SHA256SUMS -sS && fetch SHA256SUMS.sig -sS; } || fail "couldn't get the release. Check your connection to github.com and try again."
is_signed SHA256SUMS || fail "the release isn't signed with Raylith's key, so it may not be genuine."
# the version is in the name, so an old release can't be passed off as the one asked for
file=$(awk -v end="-$version${version:+-}$kind" 'substr($2, length($2) - length(end) + 1) == end { print $2; exit }' "$tmp/SHA256SUMS")
[ -n "$file" ] || fail "the release has no build for this kind of computer ($os, $arch)."
case $file in */*) fail "the release's list of files is damaged." ;; esac

echo "Downloading $file…"
fetch "$file" --progress-bar || fail "the download didn't finish."
(cd "$tmp" && grep -F "  $file" SHA256SUMS | check_sums >/dev/null 2>&1) || fail "the download is damaged (its checksum is wrong)."
rm -rf "${staged:?}"
stage_$os "$file"

rm -rf "${previous:?}"
if [ -e "$app" ]; then mv "$app" "$previous" || fail "the installed Raylith couldn't be moved aside."; fi
if ! mv "$staged" "$app"; then
	if [ -e "$previous" ]; then mv "$previous" "$app"; fi
	fail "it couldn't be put in $apps."
fi
rm -rf "${previous:?}"

now=${file%-"$kind"}
echo "Installed Raylith Editor ${now##*-} in $apps."
if [ $os = linux ]; then
	if add_to_menu; then echo "It's in your applications menu."; else echo "It couldn't be added to your applications menu: start it with $app/raylith"; fi
fi
if pgrep -x raylith >/dev/null 2>&1; then echo "Raylith is open: quit it and open it again to use this version."; fi
