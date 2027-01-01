#!/bin/bash
# On GitHub's machine: opens app/…/raylith several ways at once, each on a screen of its own,
# and says what each one shows and where the program is (see .github/workflows/blank.yml).
#   scripts/ci/blank.sh seen
set -uo pipefail
[ "${GITHUB_ACTIONS:-}" = true ] || { echo "This is for GitHub's machines." >&2; exit 1; }
seen=$PWD/$1
mkdir -p "$seen"
raylith=$(find "$PWD/app" -type f -name raylith | head -1)
vulkaninfo --summary 2>&1 | grep -E 'deviceName|driverInfo' || true

# try SCREEN NAME WINDOW-MANAGER [VARIABLE=value …]
try() {
	local screen=$1 name=$2 manager=$3; shift 3
	export DISPLAY=:$screen HOME=$(mktemp -d)
	Xvfb ":$screen" -screen 0 1400x900x24 > /dev/null 2>&1 &
	sleep 2
	[ "$manager" = none ] || { "$manager" > /dev/null 2>&1 & }
	sleep 1
	env "$@" timeout -k 2 60 "$raylith" > "$seen/$name.log" 2>&1 &
	sleep 12
	local pid id
	pid=$(pgrep -P $! | head -1)
	shot "$name" first
	sudo timeout 40 gdb -p "$pid" -batch -ex 'thread apply all bt 30' > "$seen/$name.stacks" 2>&1
	id=$(timeout 5 xdotool search --name Raylith | tail -1)
	[ -z "$id" ] || timeout 5 xdotool windowsize "$id" 1200 800
	timeout 5 xdotool mousemove 500 400 mousemove 520 420
	sleep 4
	shot "$name" resized
	echo "$name: $(ps -o stat=,time= -p "$pid") | $(wc -l < "$seen/$name.log") lines"
	kill "$pid"
}
shot() { timeout 20 import -window root "$seen/$1-$2.png" && echo "$1 $2: $(convert "$seen/$1-$2.png" -format %k info:) colours"; }

try 91 opengl openbox RAYLITH_LOG=info VK_ICD_FILENAMES=/nowhere VK_DRIVER_FILES=/nowhere &
try 92 narrow openbox RAYLITH_LOG=info LP_NATIVE_VECTOR_WIDTH=128 LP_NUM_THREADS=0 &
try 93 plain openbox RAYLITH_LOG=info &
wait
