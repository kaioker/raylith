#!/bin/bash
# On GitHub's machine, never on yours: installs the build in dist/ with install.sh, as
# people do, and opens it on two projects: one here, one on a "server" over ssh (this same
# machine, which it makes itself a login to). Pictures and logs go into the folder given.
#   scripts/ci/linux.sh seen
set -euo pipefail
[ "${GITHUB_ACTIONS:-}" = true ] || { echo "This is for GitHub's machines: it changes the account it runs in." >&2; exit 1; }
cd "$(dirname "$0")/../.."
seen=$PWD/$1
mkdir -p "$seen"
version=$(cat VERSION)
file=$(basename dist/raylith-"$version"-linux-*.tar.gz)

echo "== a release of it, signed with a key made here"
release=$(mktemp -d)
mkdir -p "$release/latest/download"
cp "dist/$file" "$release/latest/download/"
cd "$release/latest/download"
sha256sum "$file" > SHA256SUMS
openssl ecparam -genkey -name prime256v1 -noout -out "$release/key"
openssl dgst -sha256 -sign "$release/key" -out SHA256SUMS.sig SHA256SUMS
cd - >/dev/null
openssl ec -in "$release/key" -pubout -out "$release/public" 2>/dev/null
awk -v key="$release/public" '/BEGIN PUBLIC KEY/ { while ((getline line < key) > 0) print line; skip = 1 } !skip { print } /END PUBLIC KEY/ { skip = 0 }' install.sh |
	sed "s|https://github.com/\$repo/releases|file://$release|" > "$release/install.sh"
sh "$release/install.sh"
sh "$release/install.sh"   # again, as an update does
ls -la ~/.local/share/raylith-editor ~/.local/bin/raylith
cat ~/.local/share/applications/com.raylith.editor.desktop

echo "== two projects and a server"
project() {
	mkdir -p "$1/src"
	printf '# Shop\n' > "$1/README.md"
	printf 'fn main() {\n    println!("hello");\n}\n' > "$1/src/main.rs"
	git -C "$1" init -q
	git -C "$1" add .
	git -C "$1" -c user.name=ann -c user.email=ann@example.com commit -q -m "Start"
	printf 'More to come.\n' >> "$1/README.md"
}
project "$HOME/here"
project "$HOME/shop"
mkdir -p ~/.ssh && chmod 700 ~/.ssh
ssh-keygen -q -t ed25519 -N '' -f ~/.ssh/id_ed25519
cat ~/.ssh/id_ed25519.pub >> ~/.ssh/authorized_keys
chmod 600 ~/.ssh/authorized_keys
chmod go-w ~
sudo mkdir -p /run/sshd
sudo /usr/sbin/sshd -p 2222
printf 'Host CEDAR\n  HostName 127.0.0.1\n  Port 2222\n' >> ~/.ssh/config
ssh-keyscan -p 2222 127.0.0.1 >> ~/.ssh/known_hosts 2>/dev/null
ssh CEDAR true

echo "== open it"
mkdir -p ~/.config/Raylith
reopen() { printf '[{"mode":"%s","host":"%s","root":"%s"}]' "$1" "$2" "$3" > ~/.config/Raylith/reopen.json; }
export DISPLAY=:99
Xvfb :99 -screen 0 1400x900x24 >/dev/null 2>&1 &
sleep 2
openbox >/dev/null 2>&1 &

# picture NAME: takes it, and says whether there's anything in the window but one colour
picture() {
	timeout 20 import -window root "$seen/$1.png" || return 1
	colours=$(convert "$seen/$1.png" -gravity center -crop 80%x80%+0+0 +repage -format %k info:)
	echo "$1: $colours colours"
	[ "$colours" -gt 20 ]
}

# Nothing was drawn: does anything else draw here, and which setting of the graphics driver helps?
blank() {
	vulkaninfo --summary 2>&1 | grep -E 'deviceName|driverInfo|apiVersion' || true
	grep -vE 'DEBUG|TRACE' "$seen/$1.log" | head -60
	try cube vkcube
	try plain env RAYLITH_LOG=debug ~/.local/bin/raylith
	try suboptimal env vk_x11_ignore_suboptimal=true ~/.local/bin/raylith
	try immediate env MESA_VK_WSI_PRESENT_MODE=immediate ~/.local/bin/raylith
	try noshm env MESA_VK_WSI_DEBUG=noshm LIBGL_DRI3_DISABLE=1 ~/.local/bin/raylith
	pkill openbox || true
	try nowm env RAYLITH_LOG=debug ~/.local/bin/raylith
}
try() {
	name=blank-$1; shift
	timeout -k 2 40 "$@" > "$seen/$name.log" 2>&1 &
	tried=$!
	sleep 7
	picture "$name" || true
	id=$(timeout 10 xdotool search --name 'Raylith|cube' | tail -1) || true
	if [ -n "$id" ]; then # without one, these would wait for a click
		timeout 10 xwininfo -id "$id" | grep -E 'Width|Height|Depth|Map State' | tr -s ' \n' ' ' || true
		timeout 20 import -window "$id" "$seen/$name-window.png" && convert "$seen/$name-window.png" -format 'its own picture: %k colours\n' info: || true
	else
		echo "$name: no window by that name"
	fi
	grep -iE 'suboptimal|timeout|error|lost' "$seen/$name.log" | sort | uniq -c | sort -rn | cut -c1-200 | head -12 || true
	kill $tried || true
	wait $tried 2>/dev/null || true
}

# look NAME CHECK: opens what reopen() says, and waits for CHECK to be true
export RAYLITH_LOG=info
look() {
	~/.local/bin/raylith > "$seen/$1.log" 2>&1 &
	app=$!
	good=no
	for _ in $(seq 30); do
		sleep 2
		kill -0 $app 2>/dev/null || break
		if eval "$2"; then good=yes; break; fi
	done
	sleep 6
	drawn=yes
	picture "$1" || drawn=no
	xdotool search --name 'Raylith|raylith|shop|here' getwindowname %@ || true
	kill -0 $app 2>/dev/null || { echo "$1: Raylith stopped by itself"; cat "$seen/$1.log"; exit 1; }
	[ $good = yes ] || { echo "$1: it didn't get that far"; cat "$seen/$1.log"; ps -ef | grep -i raylith; exit 1; }
	kill $app
	wait $app 2>/dev/null || true
	[ $drawn = yes ] || { echo "$1: Raylith's window is blank"; blank "$1"; exit 1; }
	echo "$1: fine"
}
rm -f ~/.config/Raylith/reopen.json
look hosts 'xdotool search --name "Raylith Editor" >/dev/null'
reopen local "" "$HOME/here"
look here 'pgrep -f "raylithd .*$HOME/here" >/dev/null'
reopen ssh CEDAR "$HOME/shop"
look server 'pgrep -f "$HOME/.raylith/.*raylithd" >/dev/null'

echo "== and take it off"
sh ~/.local/share/raylith-editor/install.sh remove
[ ! -e ~/.local/share/raylith-editor ] && [ ! -L ~/.local/bin/raylith ] && [ ! -e ~/.local/share/applications/com.raylith.editor.desktop ]
